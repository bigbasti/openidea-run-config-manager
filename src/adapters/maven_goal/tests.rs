//! Launch, validation, detection and the editor's `loadTasks`. Ports of
//! `test/MavenGoalAdapter.build.test.ts` (`buildCommand`, `detect`, `prepareLaunch`, metadata) plus
//! the `buildCwd` of `ExecutionService.ts`. TS `/proj` is the project folder `proj` of a project
//! rooted at `/ws`; `tests_discover.rs` ports `discoverMavenGoals.test.ts`.

use openidea_plugin::mock::MockHost;
use openidea_plugin::{ProcessOutput, SdkInfo};
use serde_json::{json, Value};

use super::*;
use crate::adapters::java_shared::discover::DiscoverError;
use crate::util::platform::{self, Platform};

fn cfg(overrides: Value) -> RunConfig {
    let mut to = json!({"goal": "clean install", "jdkPath": "", "mavenPath": "", "buildRoot": ""});
    if let Some(o) = overrides.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in o {
            to[k] = v.clone();
        }
    }
    let mut c = json!({"id": "eeeeeeee-1111-2222-3333-444444444444", "name": "x", "type": "maven-goal", "projectPath": "",
        "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to});
    for (k, v) in overrides.as_object().unwrap() {
        if k != "typeOptions" {
            c[k] = v.clone();
        }
    }
    RunConfig::from_value(c).unwrap()
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch_on(c: &RunConfig, p: Platform) -> LaunchSpec {
    MavenGoal.launch(c, &ctx_for(p)).unwrap()
}

fn launch(c: &RunConfig) -> LaunchSpec {
    launch_on(c, Platform::Mac)
}

fn lits(ws: &[&str]) -> Vec<Word> {
    ws.iter().map(|w| Word::lit(w)).collect()
}

fn env_of(s: &LaunchSpec, k: &str) -> Option<Word> {
    s.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
}

// ---- buildCommand ----

#[test]
fn basic_goal_passes_through_split_args() {
    let s = launch(&cfg(json!({"typeOptions": {"goal": "clean install"}})));
    assert_eq!(s.program, Word::lit("mvn"));
    assert_eq!(s.args, lits(&["clean", "install"]));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).program, Word::lit("mvn.cmd"));
}

#[test]
fn uses_maven_path_bin_mvn_when_set() {
    let c = cfg(json!({"typeOptions": {"mavenPath": "/opt/maven"}}));
    assert_eq!(launch(&c).program, Word::lit("/opt/maven/bin/mvn"));
    let c = cfg(json!({"typeOptions": {"mavenPath": "/opt/maven/"}}));
    assert_eq!(launch(&c).program, Word::lit("/opt/maven/bin/mvn"));
    let c = cfg(json!({"typeOptions": {"mavenPath": "C:\\maven\\apache-maven-3.9.6\\"}}));
    assert_eq!(launch_on(&c, Platform::Windows).program, Word::lit("C:\\maven\\apache-maven-3.9.6\\bin\\mvn.cmd"));
}

#[test]
fn preserves_quoted_arguments() {
    let s = launch(&cfg(json!({"typeOptions": {"goal": "liquibase:dropAll -Dliquibase.url=\"jdbc:h2:mem:foo\""}})));
    assert_eq!(s.args, lits(&["liquibase:dropAll", "-Dliquibase.url=jdbc:h2:mem:foo"]));
}

#[test]
fn variables_resolve_in_the_goal() {
    let s = launch(&cfg(json!({"typeOptions": {"goal": "verify -Pprod -Dout=${workspaceFolder}/out -Ddb=${env:DB}"}})));
    assert_eq!(s.args[2], Word::lit("-Dout=/ws/out"));
    assert_eq!(s.args[3].render(Platform::Mac), "'-Ddb='\"${DB}\"");
}

#[test]
fn program_and_vm_args_are_not_passed() {
    let s = launch(&cfg(json!({"programArgs": "--foo", "vmArgs": "-Xmx1g"})));
    assert_eq!(s.args, lits(&["clean", "install"]));
}

// ---- cwd: `buildCwd` of ExecutionService.ts knows only the project path for this type ----

#[test]
fn cwd_is_the_project_path_not_the_build_root() {
    assert_eq!(launch(&cfg(json!({}))).cwd, Word::lit("/ws"));
    assert_eq!(launch(&cfg(json!({"projectPath": "backend"}))).cwd, Word::lit("/ws/backend"));
    assert_eq!(launch_on(&cfg(json!({"projectPath": "backend"})), Platform::Windows).cwd, Word::lit("C:\\ws\\backend"));
    let c = cfg(json!({"projectPath": "backend", "typeOptions": {"buildRoot": "/git/demo"}}));
    assert_eq!(launch(&c).cwd, Word::lit("/ws/backend"));
}

// ---- prepareLaunch ----

#[test]
fn color_output_and_jdk_set_the_environment() {
    let s = launch(&cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21", "colorOutput": true}})));
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/opt/jdk-21")));
    assert_eq!(env_of(&s, "FORCE_COLOR"), Some(Word::lit("1")));
    assert_eq!(env_of(&s, "CLICOLOR_FORCE"), Some(Word::lit("1")));
    assert_eq!(s.path_prepend, vec![Word::lit("/opt/jdk-21/bin")]);
    assert!(s.env.iter().all(|(k, _)| k != "PATH"));
    let s = launch_on(&cfg(json!({"typeOptions": {"jdkPath": "C:\\jdk-21"}})), Platform::Windows);
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("C:\\jdk-21")));
    assert_eq!(s.path_prepend, vec![Word::lit("C:\\jdk-21\\bin")]);
}

#[test]
fn no_environment_without_jdk_and_color() {
    for c in [cfg(json!({})), cfg(json!({"typeOptions": {"colorOutput": false, "jdkPath": "  "}}))] {
        let s = launch(&c);
        assert!(s.env.is_empty() && s.path_prepend.is_empty());
    }
}

#[test]
fn no_files_no_exit_hook_no_watcher() {
    let c = cfg(json!({}));
    let s = launch(&c);
    assert!(s.files.is_empty() && s.on_exit.is_none());
    assert!(MavenGoal.watch_launch(&c, &ctx_for(Platform::Mac)).is_none());
}

// ---- validation (MavenGoalTypeOptionsSchema) ----

#[test]
fn a_goal_is_required() {
    assert!(MavenGoal.validate(&cfg(json!({}))).is_empty());
    for blank in ["", "  "] {
        let e = MavenGoal.validate(&cfg(json!({"typeOptions": {"goal": blank}})));
        assert_eq!(
            e.into_iter().map(|e| (e.field_key, e.message)).collect::<Vec<_>>(),
            [("typeOptions.goal".to_string(), "goal is required — at least one Maven phase or goal".to_string())]
        );
    }
}

// ---- metadata ----

#[test]
fn registered_without_a_folder_pick() {
    let a = crate::adapters::adapter("maven-goal").unwrap();
    assert_eq!((a.kind(), a.label()), ("maven-goal", "Maven Goal"));
    assert!(!a.needs_folder_pick());
    assert!(a.editor_actions().is_some());
}

// ---- detect ----

fn host_with(files: &[(&str, &str)]) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    for (p, t) in files {
        host.add_file(p, t);
    }
    host
}

fn detect(host: &MockHost, folder: &str) -> Detection {
    MavenGoal.detect(&host.invocation().project().unwrap(), folder)
}

fn is_detected(d: &Detection) -> bool {
    d.context.as_object().is_some_and(|c| !c.is_empty())
}

#[test]
fn not_detected_without_a_pom() {
    let h = host_with(&[]);
    let d = detect(&h, "proj");
    assert!(!is_detected(&d));
    assert_eq!(d.defaults, json!({"type": "maven-goal", "typeOptions": {"goal": "", "colorOutput": true}}));
    assert!(d.pending.is_empty());
}

#[test]
fn matches_any_pom_even_on_spring_boot_projects() {
    // Unlike the Java adapter, maven-goal does not bail on framework markers: running
    // `mvn clean install` on a Spring Boot project is a valid use case.
    let h = host_with(&[("proj/pom.xml", "<project><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></project>")]);
    let d = detect(&h, "proj");
    assert!(is_detected(&d));
    assert_eq!(d.defaults["type"], "maven-goal");
}

#[test]
fn defaults_and_context_have_the_keys_of_the_ts_adapter() {
    let h = host_with(&[("proj/pom.xml", "<project/>")]);
    let d = detect(&h, "proj");
    assert_eq!(
        d.defaults,
        json!({"type": "maven-goal", "typeOptions": {"goal": "", "jdkPath": "", "mavenPath": "", "buildRoot": "", "colorOutput": true}})
    );
    let keys: Vec<&str> = d.context.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["jdks", "mavenInstalls", "buildRoot", "loadedGoals"]);
    assert_eq!(d.context["buildRoot"], "/ws/proj");
    assert_eq!(d.context["loadedGoals"], json!([]));
    assert_eq!(d.pending, ["typeOptions.jdkPath", "typeOptions.mavenPath"]);
}

#[test]
fn a_module_finds_the_reactor_root() {
    let h = host_with(&[("pom.xml", "<project><modules><module>api</module></modules></project>"), ("api/pom.xml", "<project/>")]);
    let d = detect(&h, "api");
    assert_eq!(d.context["buildRoot"], "/ws");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "/ws");
    // The root itself: no override.
    let d = detect(&h, "");
    assert_eq!(d.context["buildRoot"], "/ws");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "");
}

// ---- tools, streaming, golden ----

fn sdk(kind: &str, path: &str, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo { kind: kind.into(), name: kind.into(), path: path.into(), version: version.map(Into::into), source: "idea".into(), home: None, active }
}

fn fixture_host() -> MockHost {
    let h = host_with(&[("demo/pom.xml", include_str!("../../../tests/fixtures/maven-goal/demo/pom.xml")), ("demo/api/pom.xml", include_str!("../../../tests/fixtures/maven-goal/demo/api/pom.xml"))]);
    h.set_sdks(vec![
        sdk("jdk", "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home", Some("21.0.2"), true),
        sdk("maven", "/opt/homebrew/opt/maven/libexec", Some("3.9.6"), false),
    ]);
    h.on_process("sh", |args, _| {
        let out = if args.last().is_some_and(|a| a == "env") { "HOME=/Users/u\n" } else { "" };
        Ok(ProcessOutput { status: Some(if out.is_empty() { 1 } else { 0 }), stdout: out.into(), stderr: String::new() })
    });
    h
}

fn run_slow(h: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    MavenGoal.detect_slow(&h.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

#[test]
fn slow_detection_streams_jdks_then_versions_then_maven_installs_only() {
    let h = fixture_host();
    let p = run_slow(&h, "demo/api");
    assert_eq!(p.len(), 3);
    assert_eq!(p[0].defaults_patch, Some(json!({"typeOptions": {"jdkPath": "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"}})));
    assert_eq!(p[1].resolved, ["typeOptions.jdkPath"]);
    assert_eq!(p[2].resolved, ["typeOptions.mavenPath"]);
    assert_eq!(p[2].context_patch, json!({"mavenInstalls": ["/opt/homebrew/opt/maven/libexec"]}));
    assert_eq!(p[2].defaults_patch, Some(json!({"typeOptions": {"mavenPath": "/opt/homebrew/opt/maven/libexec"}})));
}

#[test]
fn slow_detection_bails_without_a_pom() {
    let h = host_with(&[("proj/build.gradle", "x")]);
    assert!(run_slow(&h, "proj").is_empty());
}

/// The editor's context after detection and every streaming patch.
#[test]
fn maven_goal_context_golden() {
    let h = fixture_host();
    let mut ctx = detect(&h, "demo/api").context;
    for p in run_slow(&h, "demo/api") {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let keys: Vec<&str> = ctx.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["jdks", "mavenInstalls", "buildRoot", "loadedGoals"]);
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/maven-goal.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}

// ---- editor messages ----

const DESCRIBE_OUT: &str = "[INFO] Scanning\nliquibase:update\n  Description: Applies the changelog.\n\nliquibase:dropAll\n  Description: Drops everything.\n";
const POM: &str = "<project><build><plugins><plugin><groupId>org.liquibase</groupId><artifactId>liquibase-maven-plugin</artifactId></plugin></plugins></build></project>";

fn session() -> EditorSession {
    EditorSession::new(crate::editor::Mode::Create, "maven-goal", "/ws", "")
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Option<Vec<Value>> {
    MavenGoal.editor_actions().unwrap().on_message(cmd, &msg, s)
}

fn load(overrides: Value, s: &mut EditorSession) -> Vec<Value> {
    act("loadTasks", json!({"config": cfg(overrides).to_value()}), s).unwrap()
}

fn kinds(replies: &[Value]) -> Vec<&str> {
    replies.iter().map(|r| r["cmd"].as_str().unwrap()).collect()
}

fn answering(h: &MockHost, status: i32, stdout: &str) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (s, out) = (seen.clone(), stdout.to_string());
    h.on_process("sh", move |args, _| {
        s.borrow_mut().push(args.last().unwrap().clone());
        Ok(ProcessOutput { status: Some(status), stdout: out.clone(), stderr: String::new() })
    });
    seen
}

#[test]
fn load_tasks_posts_the_goal_list() {
    let h = host_with(&[("pom.xml", POM)]);
    let seen = answering(&h, 0, DESCRIBE_OUT);
    let mut s = session();
    let r = load(json!({"typeOptions": {"jdkPath": "/opt/jdk-21", "mavenPath": "/opt/maven"}}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert_eq!(r[0]["kind"], "maven-goal");
    let goals = r[0]["context"]["loadedGoals"].as_array().unwrap();
    let values: Vec<&str> = goals.iter().map(|g| g["value"].as_str().unwrap()).collect();
    assert_eq!(&values[..2], ["clean", "validate"]);
    assert_eq!(&values[9..], ["liquibase:dropAll", "liquibase:update"]);
    assert_eq!(goals[9], json!({"value": "liquibase:dropAll", "description": "Drops everything."}));
    assert_eq!(s.context["loadedGoals"], r[0]["context"]["loadedGoals"], "kept in the session for later schema rebuilds");
    let script = seen.borrow()[0].clone();
    assert!(script.contains("cd '/ws' || exit 1"), "{script}");
    assert!(script.contains("export JAVA_HOME='/opt/jdk-21'"), "{script}");
    assert!(script.contains("exec '/opt/maven/bin/mvn' '-B' 'help:describe'"), "{script}");
    assert_eq!(h.tasks().len(), 1);
    assert_eq!(crate::util::calls::count("start"), 1, "watched through host::start");
    let info: Vec<String> = h.notifications().into_iter().map(|n| n.body).collect();
    assert_eq!(info, ["Loaded 11 Maven entries (lifecycle phases + plugin goals)."]);
}

#[test]
fn load_tasks_reads_the_pom_of_the_build_root_or_the_project() {
    let h = host_with(&[("backend/pom.xml", POM)]);
    let seen = answering(&h, 0, DESCRIBE_OUT);
    let mut s = session();
    let r = load(json!({"projectPath": "backend"}), &mut s);
    assert_eq!(r[0]["context"]["loadedGoals"].as_array().unwrap().len(), 11);
    assert!(seen.borrow()[0].contains("cd '/ws/backend' || exit 1"));
    // A build root outside the project is read through the shell.
    let h = host_with(&[]);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s2 = seen.clone();
    h.on_process("sh", move |args, _| {
        let script = args.last().unwrap().clone();
        s2.borrow_mut().push(script.clone());
        let out = if script.starts_with("cat -- ") { POM } else { DESCRIBE_OUT };
        Ok(ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    let mut s = session();
    let r = load(json!({"typeOptions": {"buildRoot": "/git/demo"}}), &mut s);
    assert_eq!(r[0]["context"]["loadedGoals"].as_array().unwrap().len(), 11);
    assert!(seen.borrow().iter().any(|x| x.contains("cd '/git/demo' || exit 1")));
}

#[test]
fn load_tasks_without_a_pom_lists_the_phases() {
    let h = host_with(&[]);
    let mut s = session();
    let r = load(json!({}), &mut s);
    assert_eq!(r[0]["context"]["loadedGoals"].as_array().unwrap().len(), 9);
    assert!(h.process_runs().is_empty());
}

#[test]
fn load_tasks_falls_back_to_prefixes_when_mvn_fails() {
    let h = host_with(&[("pom.xml", POM)]);
    answering(&h, 127, "");
    let mut s = session();
    let r = load(json!({}), &mut s);
    let goals = r[0]["context"]["loadedGoals"].as_array().unwrap();
    assert_eq!(goals.last().unwrap()["value"], "liquibase:");
}

#[test]
fn load_tasks_on_windows_runs_mvn_cmd() {
    let h = MockHost::install().with_capabilities(&["project.read", "process:powershell"]);
    platform::set_for_test(Platform::Windows);
    h.set_project_root(Some("C:\\ws"));
    h.add_file("pom.xml", POM);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s2 = seen.clone();
    h.on_process("powershell", move |args, _| {
        s2.borrow_mut().push(args.last().unwrap().clone());
        Ok(ProcessOutput { status: Some(0), stdout: DESCRIBE_OUT.into(), stderr: String::new() })
    });
    let mut s = EditorSession::new(crate::editor::Mode::Create, "maven-goal", "C:\\ws", "");
    let r = load(json!({}), &mut s);
    assert_eq!(r[0]["context"]["loadedGoals"].as_array().unwrap().len(), 11);
    let script = seen.borrow()[0].clone();
    assert!(script.contains("Set-Location -LiteralPath 'C:\\ws'"), "{script}");
    assert!(script.contains("& 'mvn.cmd' '-B' 'help:describe'"), "{script}");
}

#[test]
fn a_cancelled_load_only_clears_the_busy_state() {
    let h = host_with(&[]);
    let r = failure_replies(&session(), "Maven phases & plugin goals", &DiscoverError::Cancelled);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert!(h.notifications().is_empty());
}

#[test]
fn other_messages_are_handled_or_ignored() {
    let _h = host_with(&[]);
    let mut s = session();
    assert_eq!(act("recomputeClasspath", json!({}), &mut s), None);
    assert_eq!(act("detectPort", json!({}), &mut s), None);
    let r = act("validateProjectPath", json!({"fieldKey": "projectPath", "projectPath": "", "buildTool": "maven"}), &mut s).unwrap();
    assert_eq!(r[0]["cmd"], "projectPathValidated");
}

#[test]
fn a_project_that_is_not_open_is_reported() {
    let _h = host_with(&[]);
    let mut s = session();
    s.root = "/elsewhere".into();
    let r = act("loadTasks", json!({"config": cfg(json!({})).to_value()}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["error"]);
}
