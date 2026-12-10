//! Launch, validation and editor actions. Ports of `test/QuarkusAdapter.build.test.ts`
//! (`buildCommand`, `prepareLaunch`) plus the `buildCwd` of `ExecutionService.ts`. TS expectations
//! of a shell-quoted argument (`-Dquarkus.args='--x'`) are the argument itself here: the launch
//! script quotes every argument. The `getDebugConfig` cases and every `-Ddebug` / `-DdebugHost`
//! flag are out of scope (no debugging in this port) and asserted absent instead.

use openidea_plugin::mock::MockHost;
use serde_json::{json, Value};

use super::*;
use crate::util::platform::{self, Platform};

fn cfg(overrides: Value) -> RunConfig {
    let mut to = json!({"launchMode": "maven", "buildTool": "maven", "gradleCommand": "./gradlew", "profile": "", "jdkPath": "",
        "module": "", "gradlePath": "", "mavenPath": "", "buildRoot": ""});
    if let Some(o) = overrides.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in o {
            to[k] = v.clone();
        }
    }
    let mut c = json!({"id": "cccccccc-1111-2222-3333-444444444444", "name": "x", "type": "quarkus", "projectPath": "backend",
        "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to});
    for (k, v) in overrides.as_object().unwrap() {
        if k != "typeOptions" {
            c[k] = v.clone();
        }
    }
    RunConfig::from_value(c).unwrap()
}

fn gradle(overrides: Value) -> RunConfig {
    let mut o = overrides;
    let mut to = json!({"launchMode": "gradle", "buildTool": "gradle"});
    if let Some(x) = o.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in x {
            to[k] = v.clone();
        }
    }
    o["typeOptions"] = to;
    cfg(o)
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch_on(c: &RunConfig, p: Platform) -> LaunchSpec {
    Quarkus.launch(c, &ctx_for(p)).unwrap()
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

fn no_debug_flags(s: &LaunchSpec) {
    let flags: Vec<String> = s.args.iter().map(|a| a.render_arg(Platform::Mac)).filter(|a| a.contains("-Ddebug")).collect();
    assert!(flags.is_empty(), "debugging is out of scope: {flags:?}");
}

// ---- buildCommand (Maven) ----

#[test]
fn maven_basic_quarkus_dev() {
    let s = launch(&cfg(json!({})));
    assert_eq!(s.program, Word::lit("mvn"));
    assert_eq!(s.args, lits(&["quarkus:dev"]));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).program, Word::lit("mvn.cmd"));
    no_debug_flags(&s);
}

#[test]
fn maven_uses_the_binary_of_maven_path() {
    let c = cfg(json!({"typeOptions": {"mavenPath": "/opt/maven/apache-maven-3.9.6"}}));
    assert_eq!(launch(&c).program, Word::lit("/opt/maven/apache-maven-3.9.6/bin/mvn"));
    let c = cfg(json!({"typeOptions": {"mavenPath": "C:\\maven\\apache-maven-3.9.6\\"}}));
    assert_eq!(launch_on(&c, Platform::Windows).program, Word::lit("C:\\maven\\apache-maven-3.9.6\\bin\\mvn.cmd"));
}

#[test]
fn maven_adds_the_profile_and_omits_a_blank_one() {
    let s = launch(&cfg(json!({"typeOptions": {"profile": "dev"}})));
    assert_eq!(s.args, lits(&["quarkus:dev", "-Dquarkus.profile=dev"]));
    let s = launch(&cfg(json!({"typeOptions": {"profile": "   "}})));
    assert_eq!(s.args, lits(&["quarkus:dev"]));
    let s = launch(&cfg(json!({"typeOptions": {"profile": " staging "}})));
    assert_eq!(s.args[1], Word::lit("-Dquarkus.profile=staging"));
}

#[test]
fn a_custom_debug_port_adds_no_debug_flag() {
    // The TS adapter passes `-Ddebug=<port>` unconditionally; debugging is not part of this port.
    for mode in [cfg(json!({"typeOptions": {"debugPort": 5006}})), gradle(json!({"typeOptions": {"debugPort": 5006}}))] {
        let s = launch(&mode);
        no_debug_flags(&s);
        assert!(s.args.iter().all(|a| *a != Word::lit("-DdebugHost=0.0.0.0")));
    }
}

#[test]
fn maven_passes_program_args_via_quarkus_args() {
    let s = launch(&cfg(json!({"programArgs": "--config=local.yml"})));
    assert!(s.args.contains(&Word::lit("-Dquarkus.args=--config=local.yml")));
    let s = launch(&cfg(json!({"programArgs": "--a=1 \"--b=x y\""})));
    assert_eq!(s.args[1], Word::lit("-Dquarkus.args=--a=1 --b=x y"));
}

#[test]
fn maven_passes_vm_args_via_jvm_args() {
    let s = launch(&cfg(json!({"vmArgs": "-Xmx2g"})));
    assert!(s.args.contains(&Word::lit("-Djvm.args=-Xmx2g")));
    let s = launch(&cfg(json!({"vmArgs": "  -Xmx1g -Dx=1  ", "programArgs": "--p", "typeOptions": {"profile": "dev"}})));
    assert_eq!(s.args, lits(&["quarkus:dev", "-Dquarkus.profile=dev", "-Dquarkus.args=--p", "-Djvm.args=-Xmx1g -Dx=1"]));
}

// ---- buildCommand (Gradle) ----

#[test]
fn gradle_basic_wrapper_console_plain_quarkus_dev() {
    let s = launch(&gradle(json!({})));
    assert_eq!(s.program, Word::lit("./gradlew"));
    assert_eq!(s.args, lits(&["--console=plain", "quarkusDev"]));
    no_debug_flags(&s);
    assert_eq!(launch_on(&gradle(json!({})), Platform::Windows).program, Word::lit(".\\gradlew.bat"));
}

#[test]
fn gradle_uses_the_system_gradle_or_gradle_path() {
    let s = launch(&gradle(json!({"typeOptions": {"gradleCommand": "gradle"}})));
    assert_eq!(s.program, Word::lit("gradle"));
    let c = gradle(json!({"typeOptions": {"gradleCommand": "gradle", "gradlePath": "/opt/gradle/gradle-8.5"}}));
    assert_eq!(launch(&c).program, Word::lit("/opt/gradle/gradle-8.5/bin/gradle"));
    assert_eq!(launch_on(&c, Platform::Windows).program, Word::lit("/opt/gradle/gradle-8.5\\bin\\gradle.bat"));
    let c = gradle(json!({"typeOptions": {"gradleCommand": "gradle"}}));
    assert_eq!(launch_on(&c, Platform::Windows).program, Word::lit("gradle.bat"));
}

#[test]
fn gradle_scopes_quarkus_dev_with_the_module_prefix() {
    let c = gradle(json!({"projectPath": "api", "typeOptions": {"buildRoot": "/ws"}}));
    let s = launch(&c);
    assert!(s.args.contains(&Word::lit(":api:quarkusDev")));
    assert!(!s.args.contains(&Word::lit("quarkusDev")));
    assert_eq!(s.cwd, Word::lit("/ws"));
    let c = gradle(json!({"projectPath": "services/api", "typeOptions": {"buildRoot": "C:\\ws"}}));
    let s = launch_on(&c, Platform::Windows);
    assert!(s.args.contains(&Word::lit(":services:api:quarkusDev")));
    // The build root is the project itself: no prefix.
    let c = gradle(json!({"projectPath": "", "typeOptions": {"buildRoot": "/ws"}}));
    assert_eq!(launch(&c).args, lits(&["--console=plain", "quarkusDev"]));
}

#[test]
fn gradle_adds_profile_program_and_vm_args_together() {
    let c = gradle(json!({"programArgs": "--config=prod.yml", "vmArgs": "-Xmx2g", "typeOptions": {"profile": "staging", "debugPort": 5099}}));
    let s = launch(&c);
    assert_eq!(s.args, lits(&["--console=plain", "quarkusDev", "-Dquarkus.profile=staging", "-Dquarkus.args=--config=prod.yml", "-Djvm.args=-Xmx2g"]));
}

// ---- cwd, variables ----

#[test]
fn cwd_is_the_build_root_or_the_project() {
    assert_eq!(launch(&cfg(json!({}))).cwd, Word::lit("/ws/backend"));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).cwd, Word::lit("C:\\ws\\backend"));
    let c = cfg(json!({"typeOptions": {"buildRoot": "/git/demo"}}));
    assert_eq!(launch(&c).cwd, Word::lit("/git/demo"));
    let c = gradle(json!({"typeOptions": {"buildRoot": "   "}}));
    assert_eq!(launch(&c).cwd, Word::lit("/ws/backend"));
    let c = cfg(json!({"typeOptions": {"buildRoot": "~/demo"}}));
    assert_eq!(launch(&c).cwd.render(Platform::Mac), "\"${HOME}\"'/demo'");
}

#[test]
fn variables_resolve_in_args_and_profile() {
    let c = cfg(json!({"programArgs": "--config=${workspaceFolder}/conf", "typeOptions": {"profile": "${env:QPROFILE}"}}));
    let s = launch(&c);
    assert_eq!(s.args[1].render(Platform::Mac), "'-Dquarkus.profile='\"${QPROFILE}\"");
    assert_eq!(s.args[2], Word::lit("-Dquarkus.args=--config=/ws/conf"));
}

// ---- prepareLaunch (env) ----

#[test]
fn color_output_sets_force_color() {
    let s = launch(&cfg(json!({"typeOptions": {"colorOutput": true}})));
    assert_eq!(env_of(&s, "FORCE_COLOR"), Some(Word::lit("1")));
    assert_eq!(env_of(&s, "CLICOLOR_FORCE"), Some(Word::lit("1")));
    assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), None, "no Spring log pattern, nothing the JVM forks inherit");
}

#[test]
fn no_force_color_when_color_output_is_omitted_or_off() {
    for c in [cfg(json!({})), cfg(json!({"typeOptions": {"colorOutput": false}}))] {
        assert_eq!(env_of(&launch(&c), "FORCE_COLOR"), None);
        assert!(launch(&c).env.is_empty());
    }
}

#[test]
fn jdk_path_sets_java_home_and_path() {
    let c = cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}}));
    let s = launch(&c);
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/opt/jdk-21")));
    assert_eq!(s.path_prepend, vec![Word::lit("/opt/jdk-21/bin")]);
    assert!(s.env.iter().all(|(k, _)| k != "PATH"));
    let c = gradle(json!({"typeOptions": {"jdkPath": "C:\\Program Files\\Java\\jdk-21"}}));
    let s = launch_on(&c, Platform::Windows);
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("C:\\Program Files\\Java\\jdk-21")));
    assert_eq!(s.path_prepend, vec![Word::lit("C:\\Program Files\\Java\\jdk-21\\bin")]);
}

#[test]
fn blank_jdk_path_inherits_java_home() {
    let s = launch(&cfg(json!({"typeOptions": {"jdkPath": "  "}})));
    assert_eq!(env_of(&s, "JAVA_HOME"), None);
    assert!(s.path_prepend.is_empty());
}

#[test]
fn unknown_launch_mode_is_an_error() {
    let c = cfg(json!({"typeOptions": {"launchMode": "java-main"}}));
    assert!(Quarkus.launch(&c, &ctx_for(Platform::Mac)).err().is_some_and(|e| e.contains("java-main")));
}

#[test]
fn quarkus_has_no_rebuild_watcher() {
    let c = gradle(json!({}));
    assert!(Quarkus.watch_launch(&c, &ctx_for(Platform::Mac)).is_none());
}

// ---- validation (QuarkusTypeOptionsSchema) ----

fn keys(c: &RunConfig) -> Vec<String> {
    Quarkus.validate(c).into_iter().map(|e| e.field_key).collect()
}

#[test]
fn valid_configurations_have_no_errors() {
    assert!(keys(&cfg(json!({}))).is_empty());
    assert!(keys(&gradle(json!({"typeOptions": {"debugPort": 5005, "colorOutput": true}}))).is_empty());
}

#[test]
fn enums_and_debug_port_are_validated() {
    assert_eq!(keys(&cfg(json!({"typeOptions": {"launchMode": "java-main"}}))), ["typeOptions.launchMode"]);
    assert_eq!(keys(&cfg(json!({"typeOptions": {"buildTool": "ant"}}))), ["typeOptions.buildTool"]);
    assert_eq!(keys(&cfg(json!({"typeOptions": {"gradleCommand": "sh"}}))), ["typeOptions.gradleCommand"]);
    assert_eq!(keys(&cfg(json!({"typeOptions": {"debugPort": 0}}))), ["typeOptions.debugPort"]);
    assert_eq!(keys(&cfg(json!({"typeOptions": {"debugPort": 70000}}))), ["typeOptions.debugPort"]);
    assert_eq!(keys(&cfg(json!({"typeOptions": {"debugPort": 1.5}}))), ["typeOptions.debugPort"]);
}

// ---- editor actions ----

fn session_host() -> (MockHost, EditorSession) {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    host.add_file("backend/pom.xml", "<project/>");
    host.add_file("backend/src/main/resources/application.properties", "quarkus.http.port=8080\n%dev.quarkus.http.port=8181\n");
    let s = EditorSession::new(crate::editor::Mode::Create, "quarkus", "/ws", "backend");
    (host, s)
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Option<Vec<Value>> {
    Quarkus.editor_actions().unwrap().on_message(cmd, &msg, s)
}

#[test]
fn detect_port_action_follows_the_profile() {
    let (_h, mut s) = session_host();
    let c = cfg(json!({"typeOptions": {"profile": "dev"}})).to_value();
    assert_eq!(act("detectPort", json!({"config": c}), &mut s).unwrap(), vec![json!({"cmd": "configPatch", "patch": {"port": 8181}, "force": true})]);
    let c = cfg(json!({})).to_value();
    assert_eq!(act("detectPort", json!({"config": c}), &mut s).unwrap()[0]["patch"]["port"], 8080);
    let mut c = cfg(json!({})).to_value();
    c["projectPath"] = json!("nowhere");
    assert_eq!(act("detectPort", json!({"config": c}), &mut s).unwrap(), Vec::<Value>::new());
}

#[test]
fn validate_project_path_action() {
    let (_h, mut s) = session_host();
    let r = act("validateProjectPath", json!({"fieldKey": "projectPath", "projectPath": "backend", "buildTool": "either"}), &mut s).unwrap();
    assert_eq!(r, vec![json!({"cmd": "projectPathValidated", "fieldKey": "projectPath", "ok": true})]);
}

#[test]
fn other_messages_are_not_handled() {
    let (_h, mut s) = session_host();
    assert_eq!(act("recomputeClasspath", json!({}), &mut s), None);
    assert_eq!(act("loadTasks", json!({}), &mut s), None);
}

#[test]
fn registered_for_quarkus() {
    let a = crate::adapters::adapter("quarkus").unwrap();
    assert_eq!((a.kind(), a.label()), ("quarkus", "Quarkus"));
    assert!(a.needs_folder_pick());
    assert!(a.editor_actions().is_some());
}

#[test]
fn debug_opens_the_dev_mode_debug_port() {
    use crate::launch::DebugKind;
    let c = cfg(json!({"typeOptions": {"debugPort": 5006}}));
    let s = Quarkus.debug_launch(&c, &ctx_for(Platform::Mac)).unwrap().unwrap();
    assert_eq!(s.args.last(), Some(&Word::lit("-Ddebug=5006")));
    assert!(!launch(&c).args.iter().any(|w| *w == Word::lit("-Ddebug=5006")), "a plain run keeps Quarkus's default");
    assert_eq!(Quarkus.debugger(&c), Some(DebugKind::Jvm { port: 5006 }));
}
