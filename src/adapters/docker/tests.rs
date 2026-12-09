//! Docker: listing and parsing (`DockerService.test.ts`), the form's detection context and golden,
//! the editor messages, validation, launch and the stop of a run (`docker stop` on both
//! platforms), and the pre-run relink (`Adapter::prepare`).

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{NotificationLevel, ProcessOutput};
use serde_json::{json, Value};

use super::service::{parse_inspect, parse_ps};
use super::*;
use crate::editor::{EditorSession, Mode};
use crate::launch::render_script;
use crate::util::platform::{self, Platform};

const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Linux, Platform::Windows];
const PS: &str = include_str!("../../../tests/fixtures/docker/ps.jsonl");
const INSPECT: &str = include_str!("../../../tests/fixtures/docker/inspect.json");
const DB_ID: &str = "b1c2d3e4f5a60000000000000000000000000000000000000000000000000001";

fn root_of(p: Platform) -> &'static str {
    if p.is_windows() { "C:\\ws" } else { "/ws" }
}

fn host_on(p: Platform) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "process:sh", "process:powershell"]);
    host.set_project_root(Some(root_of(p)));
    platform::set_for_test(p);
    crate::runs::state::set_now_for_test(1_000_000);
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    crate::util::calls::reset();
    host
}

/// Answers `docker ps` with `ps`, `docker inspect` with `inspect` and records the scripts.
fn docker_host(p: Platform, ps: &'static str, inspect: &'static str) -> (MockHost, Rc<RefCell<Vec<String>>>) {
    let host = host_on(p);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process(p.shell_program(), move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script.clone());
        let out = |stdout: &str| Ok(ProcessOutput { status: Some(0), stdout: stdout.to_string(), stderr: String::new() });
        if script.contains("'ps'") {
            out(ps)
        } else if script.contains("'inspect'") {
            if script.contains("'missing'") {
                Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: "Error: No such object: missing\n".into() })
            } else {
                out(inspect)
            }
        } else {
            out("")
        }
    });
    (host, seen)
}

/// Every docker call fails with `stderr` (daemon down).
fn docker_down(p: Platform, stderr: &'static str) -> MockHost {
    let host = host_on(p);
    host.on_process(p.shell_program(), move |_, _| Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: stderr.into() }));
    host
}

fn cfg(container_id: &str, container_name: Option<&str>, extra: Value) -> RunConfig {
    let mut to = json!({"containerId": container_id});
    if let Some(n) = container_name {
        to["containerName"] = json!(n);
    }
    let mut c = json!({
        "id": "dddddddd-1111-2222-3333-444444444444", "name": "Shop DB", "type": "docker",
        "projectPath": "", "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to
    });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    RunConfig::from_value(c).unwrap()
}

fn ctx_for(p: Platform) -> LaunchCtx {
    LaunchCtx { ide_id: "rcm-x".into(), root: root_of(p).into(), workspace_folder_name: "ws".into(), platform: p }
}

fn lits(ws: &[&str]) -> Vec<Word> {
    ws.iter().map(|w| Word::lit(w)).collect()
}

fn session(p: Platform) -> EditorSession {
    let mut s = EditorSession::new(Mode::Create, "docker", root_of(p), "");
    s.context = json!({"containers": []});
    s
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Vec<Value> {
    Docker.editor_actions().unwrap().on_message(cmd, &msg, s).unwrap()
}

fn kinds(replies: &[Value]) -> Vec<&str> {
    replies.iter().map(|r| r["cmd"].as_str().unwrap()).collect()
}

fn run_slow(host: &MockHost) -> Vec<StreamingPatch> {
    let mut patches = Vec::new();
    Docker.detect_slow(&host.invocation().project().unwrap(), "", &mut |p| patches.push(p));
    patches
}

// ---- DockerService: listing and parsing ----

#[test]
fn parse_ps_reads_the_rows_and_skips_malformed_lines() {
    let rows = parse_ps(PS);
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["shop-db", "shop-cache", "shop-api"]);
    assert_eq!(rows[0].id, DB_ID);
    assert_eq!((rows[0].image.as_str(), rows[0].state.as_str(), rows[0].status.as_str()), ("postgres:16", "running", "Up 3 hours"));
    assert_eq!(rows[0].ports, "0.0.0.0:5432->5432/tcp");
    // The first of several names, and the state in lower case.
    assert_eq!((rows[1].name.as_str(), rows[1].state.as_str()), ("shop-cache", "exited"));
}

#[test]
fn parse_ps_defaults_missing_keys_to_blank() {
    let rows = parse_ps("{\"Image\":\"x\"}\n[1,2]\n\n");
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].id.as_str(), rows[0].name.as_str(), rows[0].state.as_str()), ("", "", ""));
}

#[test]
fn parse_inspect_extracts_the_form_subset() {
    let info = parse_inspect(INSPECT).unwrap();
    assert_eq!((info.id.as_str(), info.name.as_str(), info.image.as_str(), info.state.as_str()), (DB_ID, "shop-db", "postgres:16", "running"));
    assert_eq!(info.created, "2026-01-01T00:00:00Z");
    let mut ports = info.ports.clone();
    ports.sort();
    // A binding without an ip is on all interfaces; an unbound port has no host.
    assert_eq!(
        ports,
        [
            ("".to_string(), "9187".to_string(), "tcp".to_string()),
            ("0.0.0.0:5432".to_string(), "5432".to_string(), "tcp".to_string())
        ]
    );
    assert_eq!(
        info.volumes,
        [
            ("shop-data".to_string(), "/var/lib/postgresql/data".to_string(), "z".to_string()),
            ("/srv/init".to_string(), "/docker-entrypoint-initdb.d".to_string(), "ro".to_string())
        ]
    );
    assert_eq!(info.env, ["POSTGRES_USER=demo", "TZ=UTC"]);
}

#[test]
fn parse_inspect_rejects_what_is_not_an_inspect_document() {
    for bad in ["", "[]", "{}", "not json", "[1]"] {
        assert!(parse_inspect(bad).is_none(), "{bad}");
    }
}

// ---- DockerAdapter.test.ts: needsFolderPick, detect ----

#[test]
fn docker_skips_the_wizard_folder_picker() {
    assert!(!Docker.needs_folder_pick());
    assert_eq!((Docker.kind(), Docker.label()), ("docker", "Docker"));
}

#[test]
fn detect_returns_the_empty_defaults_and_streams_the_containers() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let d = Docker.detect(&host.invocation().project().unwrap(), "");
    assert_eq!(d.defaults, json!({"type": "docker", "typeOptions": {"containerId": ""}}));
    assert_eq!(d.context, json!({"containers": []}));
    assert_eq!(d.pending, ["typeOptions.containerId"]);
    assert!(host.process_runs().is_empty(), "detect itself never runs docker");
}

#[test]
fn detect_slow_lists_the_containers_in_one_patch() {
    for p in PLATFORMS {
        let (host, seen) = docker_host(p, PS, INSPECT);
        let patches = run_slow(&host);
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].resolved, ["typeOptions.containerId"]);
        let c = &patches[0].context_patch;
        assert_eq!(c["dockerAvailable"], true);
        assert_eq!(c["dockerError"], Value::Null);
        assert_eq!(c["containers"].as_array().unwrap().len(), 3);
        assert_eq!(c["containers"][0], json!({"id": DB_ID, "name": "shop-db", "image": "postgres:16", "state": "running", "status": "Up 3 hours", "ports": "0.0.0.0:5432->5432/tcp"}));
        let script = seen.borrow()[0].clone();
        let (q, amp) = if p.is_windows() { ("'docker'", "& ") } else { ("'docker'", "") };
        assert_eq!(script, format!("{amp}{q} 'ps' '-a' '--no-trunc' '--format' '{{{{json .}}}}'"), "{p:?}");
        // A progress task, watched through `host::start`, never one blocking call.
        assert_eq!(host.tasks().len(), 1);
        assert_eq!(crate::util::calls::count("start"), 1);
    }
}

#[test]
fn detect_slow_with_the_daemon_down_says_so() {
    let host = docker_down(Platform::Mac, "Cannot connect to the Docker daemon at unix:///var/run/docker.sock.\n");
    let patches = run_slow(&host);
    let c = &patches[0].context_patch;
    assert_eq!((c["dockerAvailable"].clone(), c["containers"].clone()), (json!(false), json!([])));
    assert_eq!(c["dockerError"], "Docker isn't running or isn't installed: Cannot connect to the Docker daemon at unix:///var/run/docker.sock.");
    assert_eq!(patches[0].resolved, ["typeOptions.containerId"], "the spinner ends");
}

#[test]
fn a_hanging_docker_ps_is_cut_off_after_15_seconds() {
    let host = host_on(Platform::Mac);
    let killed = crate::proc::test::hanging(1_000, "");
    let patches = run_slow(&host);
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert!(killed.get(), "the process is killed");
    assert_eq!(host.tasks()[0].reports.len(), 15, "one report per second, then the cap");
    assert_eq!(
        patches[0].context_patch["dockerError"],
        "Docker isn't running or isn't installed (docker ps did not answer within 15 s)."
    );
}

#[test]
fn docker_not_installed_is_the_same_message() {
    let host = host_on(Platform::Mac);
    host.on_process("sh", |_, _| Ok(ProcessOutput { status: Some(127), stdout: String::new(), stderr: "sh: docker: command not found\n".into() }));
    let patches = run_slow(&host);
    assert_eq!(patches[0].context_patch["dockerError"], "Docker isn't running or isn't installed: sh: docker: command not found");
}

/// The editor's context after detection and the streaming patch.
#[test]
fn docker_context_golden() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let mut ctx = Docker.detect(&host.invocation().project().unwrap(), "").context;
    for p in run_slow(&host) {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/docker.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}

// ---- editor messages ----

#[test]
fn refresh_containers_updates_the_context_and_the_form() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let mut s = session(Platform::Mac);
    let r = act("refreshContainers", json!({}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert_eq!(r[0]["context"]["containers"].as_array().unwrap().len(), 3);
    assert_eq!(s.context["dockerAvailable"], true);
    assert_eq!(host.tasks().len(), 1);
}

#[test]
fn refresh_containers_with_the_daemon_down_shows_a_dialog_error() {
    let host = docker_down(Platform::Mac, "daemon not running\n");
    let mut s = session(Platform::Mac);
    let r = act("refreshContainers", json!({}), &mut s);
    assert_eq!(kinds(&r), ["error", "schemaUpdate"]);
    assert_eq!(r[0]["message"], "Docker isn't running or isn't installed: daemon not running");
    assert_eq!(s.context["dockerAvailable"], false);
    let _ = host;
}

#[test]
fn inspect_container_stores_the_selection_and_its_details() {
    for p in PLATFORMS {
        let (_host, seen) = docker_host(p, PS, INSPECT);
        let mut s = session(p);
        let r = act("inspectContainer", json!({"cmd": "inspectContainer", "containerId": DB_ID}), &mut s);
        assert_eq!(kinds(&r), ["schemaUpdate"]);
        assert_eq!(s.context["selectedContainerId"], DB_ID);
        assert_eq!(s.context["selectedContainerInfo"]["name"], "shop-db");
        assert_eq!(s.context["selectedContainerInfo"]["env"], json!(["POSTGRES_USER=demo", "TZ=UTC"]));
        assert_eq!(s.context["containers"].as_array().unwrap().len(), 3, "the summaries are refreshed too");
        let prefix = if p.is_windows() { "& " } else { "" };
        assert_eq!(seen.borrow()[0], format!("{prefix}'docker' 'inspect' '{DB_ID}'"));
    }
}

#[test]
fn inspect_of_an_unknown_container_clears_the_details() {
    let (_host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let mut s = session(Platform::Mac);
    s.context["selectedContainerInfo"] = json!({"name": "stale"});
    let r = act("inspectContainer", json!({"containerId": "missing"}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert_eq!(s.context["selectedContainerId"], "missing");
    assert!(s.context.get("selectedContainerInfo").is_none());
    assert_eq!(s.context["dockerAvailable"], true, "an unknown id is not an outage");
}

#[test]
fn inspect_never_passes_an_option_looking_id_to_docker() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let mut s = session(Platform::Mac);
    act("inspectContainer", json!({"containerId": "--format={{.Config.Env}}"}), &mut s);
    assert!(host.process_runs().iter().all(|r| !format!("{r:?}").contains("--format={{")), "{:?}", host.process_runs());
    assert!(s.context.get("selectedContainerInfo").is_none());
}

#[test]
fn inspect_with_the_daemon_down_waits_only_once() {
    let host = docker_down(Platform::Mac, "daemon not running\n");
    let mut s = session(Platform::Mac);
    let r = act("inspectContainer", json!({"containerId": DB_ID}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert_eq!(s.context["dockerAvailable"], false);
    assert_eq!(host.process_runs().len(), 1);
}

#[test]
fn other_messages_are_not_handled() {
    let mut s = session(Platform::Mac);
    assert!(Docker.editor_actions().unwrap().on_message("loadTasks", &json!({}), &mut s).is_none());
}

// ---- validate ----

#[test]
fn validate_requires_a_container() {
    assert_eq!(Docker.validate(&cfg(DB_ID, None, json!({}))), vec![]);
    for blank in ["", "   "] {
        let e = Docker.validate(&cfg(blank, None, json!({})));
        assert_eq!(e, vec![FieldError { field_key: "typeOptions.containerId".into(), message: "Pick a container from the dropdown, or paste its id.".into() }]);
    }
    assert_eq!(Docker.validate(&cfg("-x", None, json!({}))).len(), 1);
}

// ---- launch ----

#[test]
fn launch_attaches_to_the_container() {
    for p in PLATFORMS {
        let s = Docker.launch(&cfg(&format!(" {DB_ID} "), None, json!({})), &ctx_for(p)).unwrap();
        assert_eq!(s.program, Word::lit(&p.tool("docker")));
        assert_eq!(s.args, lits(&["start", "-a", DB_ID]));
        assert_eq!(s.cwd, Word::lit(root_of(p)));
        assert!(s.env.is_empty() && s.path_prepend.is_empty() && s.files.is_empty());
    }
}

#[test]
fn launch_without_a_container_is_refused() {
    for id in ["", "  ", "-rm"] {
        let e = Docker.launch(&cfg(id, None, json!({})), &ctx_for(Platform::Mac)).err().unwrap();
        assert!(e.starts_with("Docker: no container selected"), "{e}");
    }
}

#[test]
fn stop_stops_container_both_platforms() {
    let c = cfg("a b", None, json!({}));
    let mac = render_script(&Docker.launch(&c, &ctx_for(Platform::Mac)).unwrap(), "Shop DB", Platform::Mac);
    assert!(mac.contains("'docker' 'start' '-a' 'a b' <&0 & child=$!"), "{mac}");
    assert!(
        mac.contains("trap 'kill \"$child\" 2>/dev/null; wait \"$child\"; '\\''docker'\\'' '\\''stop'\\'' '\\''a b'\\''; exit 143' TERM INT HUP"),
        "{mac}"
    );
    assert!(mac.contains("\n'docker' 'stop' 'a b'\nexit $status\n"), "the normal end stops it too: {mac}");
    let win = render_script(&Docker.launch(&c, &ctx_for(Platform::Windows)).unwrap(), "Shop DB", Platform::Windows);
    assert!(win.contains("try {\n  & 'docker.exe' 'start' '-a' 'a b'\n"), "{win}");
    assert!(win.contains("} finally {\n  & 'docker.exe' 'stop' 'a b'\n}\nexit $code"), "{win}");
}

// ---- prepare: the auto-relink ----

const OLD: &str = "aaaaaaaaaaaa0000000000000000000000000000000000000000000000000000";
const RUN_JSON: &str = ".vscode/run.json";

/// run.json with one docker configuration and unknown keys at both levels.
fn stored(host: &MockHost, id: &str, name: Option<&str>) -> RunConfig {
    let c = cfg(id, name, json!({"x-note": "kept"}));
    let mut v = c.to_value();
    v["typeOptions"]["x-extra"] = json!(1);
    let file = json!({"version": "1.1.0", "x-top": true, "configurations": [v]});
    host.add_file(RUN_JSON, &serde_json::to_string_pretty(&file).unwrap());
    RunConfig::from_value(v).unwrap()
}

fn saved(host: &MockHost) -> Value {
    serde_json::from_str(&host.invocation().project().unwrap().read_file(RUN_JSON).unwrap()).unwrap()
}

fn notes(h: &MockHost, level: NotificationLevel) -> Vec<String> {
    h.notifications().into_iter().filter(|n| n.level == level).map(|n| n.body).collect()
}

fn prepare(host: &MockHost, c: &RunConfig, p: Platform) -> Result<Option<RunConfig>, String> {
    Docker.prepare(&host.invocation().project().unwrap(), c, &ctx_for(p))
}

#[test]
fn prepare_relinks_a_stale_id_by_name_and_persists_it() {
    for p in PLATFORMS {
        let (host, _) = docker_host(p, PS, INSPECT);
        let c = stored(&host, OLD, Some("shop-db"));
        let out = prepare(&host, &c, p).unwrap().expect("a relinked configuration");
        assert_eq!(out.opt_str("containerId"), DB_ID);
        assert_eq!(out.opt_str("containerName"), "shop-db");
        let file = saved(&host);
        let to = &file["configurations"][0]["typeOptions"];
        assert_eq!((to["containerId"].as_str(), to["containerName"].as_str()), (Some(DB_ID), Some("shop-db")));
        // Unknown keys survive (D3).
        assert_eq!((file["x-top"].clone(), file["configurations"][0]["x-note"].clone(), to["x-extra"].clone()), (json!(true), json!("kept"), json!(1)));
        assert_eq!(notes(&host, NotificationLevel::Info), ["Docker: \"Shop DB\" now points at the re-created container \"shop-db\"."]);
        // The launch then uses the new id.
        assert_eq!(Docker.launch(&out, &ctx_for(p)).unwrap().args, lits(&["start", "-a", DB_ID]));
    }
}

#[test]
fn prepare_backfills_the_name_of_a_live_container_without_changing_the_launch() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let c = stored(&host, &DB_ID[..12], None);
    assert!(prepare(&host, &c, Platform::Mac).unwrap().is_none());
    let to = saved(&host)["configurations"][0]["typeOptions"].clone();
    assert_eq!((to["containerId"].as_str(), to["containerName"].as_str()), (Some(&DB_ID[..12]), Some("shop-db")));
    assert!(notes(&host, NotificationLevel::Info).is_empty(), "silent");
}

#[test]
fn prepare_leaves_everything_when_nothing_matches() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    for (id, name) in [(OLD, None), (OLD, Some("gone")), (DB_ID, Some("shop-db"))] {
        let c = stored(&host, id, name);
        let before = host.invocation().project().unwrap().read_file(RUN_JSON).unwrap();
        assert!(prepare(&host, &c, Platform::Mac).unwrap().is_none());
        assert_eq!(host.invocation().project().unwrap().read_file(RUN_JSON).unwrap(), before, "run.json untouched for {id}/{name:?}");
    }
}

#[test]
fn prepare_does_not_overwrite_an_id_the_user_changed_meanwhile() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let c = stored(&host, OLD, Some("shop-db"));
    // run.json now names another container than the configuration prepare was given.
    stored(&host, "feedfeedfeed", Some("shop-db"));
    let out = prepare(&host, &c, Platform::Mac).unwrap();
    assert!(out.is_some(), "this launch still uses the relinked id");
    assert_eq!(saved(&host)["configurations"][0]["typeOptions"]["containerId"], "feedfeedfeed");
}

#[test]
fn prepare_with_the_daemon_down_reports_and_keeps_the_saved_id() {
    let host = docker_down(Platform::Mac, "daemon not running\n");
    let c = stored(&host, OLD, Some("shop-db"));
    let before = host.invocation().project().unwrap().read_file(RUN_JSON).unwrap();
    let e = prepare(&host, &c, Platform::Mac).unwrap_err();
    assert_eq!(e, "Docker isn't running or isn't installed: daemon not running The saved container id of \"Shop DB\" is used.");
    assert_eq!(host.invocation().project().unwrap().read_file(RUN_JSON).unwrap(), before);
}

#[test]
fn prepare_of_a_config_without_a_container_does_not_call_docker() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let c = stored(&host, "", Some("shop-db"));
    assert!(prepare(&host, &c, Platform::Mac).unwrap().is_none());
    assert!(host.process_runs().is_empty());
}

#[test]
fn prepare_still_relinks_for_this_launch_when_run_json_cannot_be_written() {
    let (host, _) = docker_host(Platform::Mac, PS, INSPECT);
    let c = stored(&host, OLD, Some("shop-db"));
    host.add_file(RUN_JSON, "{ broken");
    let out = prepare(&host, &c, Platform::Mac).unwrap().expect("relinked in memory");
    assert_eq!(out.opt_str("containerId"), DB_ID);
    assert_eq!(notes(&host, NotificationLevel::Warning).len(), 1);
    assert_eq!(host.invocation().project().unwrap().read_file(RUN_JSON).unwrap(), "{ broken", "a broken run.json is never overwritten");
}
