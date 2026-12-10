//! Launch, validation and editor actions. Port of `test/JavaAdapter.build.test.ts` (buildCommand and the
//! non-debug part of prepareLaunch) for macOS, Linux and Windows. TS expectations of a shell-quoted
//! argument (`'--x'`) are the argument itself here: the launch script quotes every argument. The debug
//! (`getDebugConfig`, JDWP / init-script) tests are out of scope.

use openidea_plugin::mock::MockHost;
use openidea_plugin::ProcessOutput;
use serde_json::{json, Value};

use super::*;
use crate::editor::EditorSession;
use crate::util::platform::{self, Platform};
use crate::util::shell::{Seg, Word};

/// `cfg()` of JavaAdapter.build.test.ts.
fn cfg(overrides: Value) -> RunConfig {
    let mut to = json!({
        "launchMode": "maven", "buildTool": "maven", "gradleCommand": "./gradlew", "mainClass": "com.example.Main",
        "classpath": "", "customArgs": "", "jdkPath": "", "module": "", "gradlePath": "", "mavenPath": "", "buildRoot": ""
    });
    if let Some(o) = overrides.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in o {
            to[k] = v.clone();
        }
    }
    let mut c = json!({
        "id": "dddddddd-1111-2222-3333-444444444444", "name": "x", "type": "java", "projectPath": "backend",
        "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to
    });
    for (k, v) in overrides.as_object().unwrap() {
        if k != "typeOptions" {
            c[k] = v.clone();
        }
    }
    RunConfig::from_value(c).unwrap()
}

fn gradle_cfg(mut o: Value) -> RunConfig {
    let mut to = json!({"launchMode": "gradle", "buildTool": "gradle"});
    if let Some(x) = o.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in x {
            to[k] = v.clone();
        }
    }
    o["typeOptions"] = to;
    cfg(o)
}

fn main_cfg(mut o: Value) -> RunConfig {
    let mut to = json!({"launchMode": "java-main", "classpath": "target/classes"});
    if let Some(x) = o.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in x {
            to[k] = v.clone();
        }
    }
    o["typeOptions"] = to;
    cfg(o)
}

fn custom_cfg(mode: &str, custom_args: &str, mut extras: Value) -> RunConfig {
    let mut to = json!({"launchMode": mode, "buildTool": if mode == "maven-custom" { "maven" } else { "gradle" }, "customArgs": custom_args});
    if let Some(x) = extras.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in x {
            to[k] = v.clone();
        }
    }
    extras["typeOptions"] = to;
    cfg(extras)
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch_on(c: &RunConfig, p: Platform) -> LaunchSpec {
    Java.launch(c, &ctx_for(p)).unwrap()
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

const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Linux, Platform::Windows];

// ---- buildCommand (Maven) ----

#[test]
fn maven_basic_exec_java() {
    let s = launch(&cfg(json!({})));
    assert_eq!(s.program, Word::lit("mvn"));
    assert_eq!(s.args, lits(&["exec:java", "-Dexec.mainClass=com.example.Main"]));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Linux).program, Word::lit("mvn"));
    let w = launch_on(&cfg(json!({})), Platform::Windows);
    assert_eq!((w.program, w.args), (Word::lit("mvn.cmd"), lits(&["exec:java", "-Dexec.mainClass=com.example.Main"])));
}

#[test]
fn maven_path_selects_the_install_per_platform() {
    let s = launch(&cfg(json!({"typeOptions": {"mavenPath": "/opt/maven/apache-maven-3.9.6"}})));
    assert_eq!(s.program, Word::lit("/opt/maven/apache-maven-3.9.6/bin/mvn"));
    let s = launch(&cfg(json!({"typeOptions": {"mavenPath": "/opt/maven/"}})));
    assert_eq!(s.program, Word::lit("/opt/maven/bin/mvn"));
    let s = launch_on(&cfg(json!({"typeOptions": {"mavenPath": "C:\\apache-maven-3.9.6\\"}})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\apache-maven-3.9.6\\bin\\mvn.cmd"));
}

#[test]
fn maven_passes_program_args_via_exec_args() {
    for p in PLATFORMS {
        let s = launch_on(&cfg(json!({"programArgs": "--config=dev.yml -v"})), p);
        assert!(s.args.contains(&Word::lit("-Dexec.args=--config=dev.yml -v")), "{p:?}");
    }
    let s = launch(&cfg(json!({"programArgs": "--a=1 \"--b=x y\""})));
    assert_eq!(s.args[2], Word::lit("-Dexec.args=--a=1 --b=x y"));
}

#[test]
fn maven_vm_args_are_not_passed() {
    for p in PLATFORMS {
        let s = launch_on(&cfg(json!({"vmArgs": "-Xmx2g"})), p);
        assert!(s.args.iter().all(|a| !a.render(p).contains("-Xmx2g") && !a.render(p).contains("jvm")), "{p:?}");
        assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), None);
    }
}

#[test]
fn maven_runs_in_build_root_when_set_else_project_dir() {
    assert_eq!(launch(&cfg(json!({}))).cwd, Word::lit("/ws/backend"));
    assert_eq!(launch(&cfg(json!({"typeOptions": {"buildRoot": "/ws"}}))).cwd, Word::lit("/ws"));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).cwd, Word::lit("C:\\ws\\backend"));
    assert_eq!(launch_on(&cfg(json!({"typeOptions": {"buildRoot": "C:\\ws"}})), Platform::Windows).cwd, Word::lit("C:\\ws"));
}

// ---- buildCommand (Gradle) ----

#[test]
fn gradle_basic_wrapper_run() {
    let s = launch(&gradle_cfg(json!({})));
    assert_eq!(s.program, Word::lit("./gradlew"));
    assert_eq!(s.args[..2], lits(&["--console=plain", "run"])[..]);
    assert_eq!(launch_on(&gradle_cfg(json!({})), Platform::Linux).program, Word::lit("./gradlew"));
    assert_eq!(launch_on(&gradle_cfg(json!({})), Platform::Windows).program, Word::lit(".\\gradlew.bat"));
}

#[test]
fn gradle_has_no_exec_main_class() {
    let s = launch(&gradle_cfg(json!({})));
    assert!(s.args.iter().all(|a| !a.render(Platform::Mac).contains("-Dexec.mainClass")));
}

#[test]
fn gradle_system_binary_from_gradle_command_and_path() {
    let s = launch(&gradle_cfg(json!({"typeOptions": {"gradleCommand": "gradle"}})));
    assert_eq!(s.program, Word::lit("gradle"));
    let s = launch(&gradle_cfg(json!({"typeOptions": {"gradleCommand": "gradle", "gradlePath": "/opt/gradle/gradle-8.5"}})));
    assert_eq!(s.program, Word::lit("/opt/gradle/gradle-8.5/bin/gradle"));
    let s = launch_on(&gradle_cfg(json!({"typeOptions": {"gradleCommand": "gradle", "gradlePath": "C:\\gradle-8.5"}})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\gradle-8.5\\bin\\gradle.bat"));
    let s = launch_on(&gradle_cfg(json!({"typeOptions": {"gradleCommand": "gradle"}})), Platform::Windows);
    assert_eq!(s.program, Word::lit("gradle.bat"));
    // The wrapper wins over a gradlePath.
    let s = launch(&gradle_cfg(json!({"typeOptions": {"gradlePath": "/opt/gradle"}})));
    assert_eq!(s.program, Word::lit("./gradlew"));
}

#[test]
fn gradle_scopes_run_with_a_module_prefix_in_a_multi_module_build() {
    let c = gradle_cfg(json!({"projectPath": "tools/importer", "typeOptions": {"buildRoot": "/ws"}}));
    let s = launch(&c);
    assert_eq!(s.cwd, Word::lit("/ws"));
    assert!(s.args.contains(&Word::lit(":tools:importer:run")));
    assert!(!s.args.contains(&Word::lit("run")));
    let c = gradle_cfg(json!({"projectPath": "tools/importer", "typeOptions": {"buildRoot": "C:\\ws"}}));
    let s = launch_on(&c, Platform::Windows);
    assert_eq!((s.cwd, s.args[1].clone()), (Word::lit("C:\\ws"), Word::lit(":tools:importer:run")));
    // Root project or no build root: plain `run` in the project directory.
    let s = launch(&gradle_cfg(json!({"projectPath": "", "typeOptions": {"buildRoot": "/ws"}})));
    assert_eq!(s.args[1], Word::lit("run"));
    let s = launch(&gradle_cfg(json!({})));
    assert_eq!((s.cwd, s.args), (Word::lit("/ws/backend"), lits(&["--console=plain", "run"])));
}

#[test]
fn gradle_passes_program_args_via_args() {
    for p in PLATFORMS {
        let s = launch_on(&gradle_cfg(json!({"programArgs": "--input=/tmp/file.csv"})), p);
        assert_eq!(s.args, lits(&["--console=plain", "run", "--args=--input=/tmp/file.csv"]), "{p:?}");
    }
}

#[test]
fn gradle_vm_args_are_not_passed() {
    let s = launch(&gradle_cfg(json!({"vmArgs": "-Xmx2g"})));
    assert!(s.args.iter().all(|a| !a.render(Platform::Mac).contains("-Xmx2g")));
    assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), None);
}

// ---- buildCommand (java-main) ----

#[test]
fn java_main_basic() {
    let s = launch(&main_cfg(json!({})));
    assert_eq!(s.program, Word::lit("java"));
    assert_eq!(s.args, lits(&["-cp", "target/classes", "com.example.Main"]));
    assert_eq!(launch_on(&main_cfg(json!({})), Platform::Windows).program, Word::lit("java.exe"));
}

#[test]
fn java_main_uses_jdk_path_java() {
    assert_eq!(launch(&main_cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}}))).program, Word::lit("/opt/jdk-21/bin/java"));
    assert_eq!(launch(&main_cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21/"}}))).program, Word::lit("/opt/jdk-21/bin/java"));
    let s = launch_on(&main_cfg(json!({"typeOptions": {"jdkPath": "C:\\jdk-21\\"}})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\jdk-21\\bin\\java.exe"));
}

#[test]
fn java_main_vm_args_before_classpath_and_main_class() {
    let s = launch(&main_cfg(json!({"vmArgs": "-Xmx1g -Dfoo=bar"})));
    assert_eq!(s.args, lits(&["-Xmx1g", "-Dfoo=bar", "-cp", "target/classes", "com.example.Main"]));
}

#[test]
fn java_main_program_args_after_main_class() {
    let s = launch(&main_cfg(json!({"programArgs": "--foo bar"})));
    assert_eq!(s.args, lits(&["-cp", "target/classes", "com.example.Main", "--foo", "bar"]));
}

#[test]
fn java_main_omits_cp_when_classpath_is_blank() {
    let s = launch(&main_cfg(json!({"typeOptions": {"classpath": "   "}})));
    assert!(!s.args.contains(&Word::lit("-cp")));
}

#[test]
fn java_main_runs_in_the_project_dir_even_with_a_build_root() {
    assert_eq!(launch(&main_cfg(json!({"typeOptions": {"buildRoot": "/ws"}}))).cwd, Word::lit("/ws/backend"));
}

/// A classpath of thousands of entries is one argument of the launch script, never an IDE argument.
#[test]
fn large_classpath_stays_in_the_launch_script() {
    for p in [Platform::Mac, Platform::Windows] {
        let sep = p.path_list_sep();
        let cp: Vec<String> = (0..3000).map(|i| format!("/home/u/.m2/repository/org/lib{i}/1.0/lib{i}-1.0.jar")).collect();
        let cp = cp.join(&sep.to_string());
        let s = launch_on(&main_cfg(json!({"typeOptions": {"classpath": cp}})), p);
        assert_eq!(s.args[1], Word::lit(&cp));
        let text = crate::launch::render_script(&s, "t", p);
        assert!(text.contains(&format!("'-cp' '{cp}'")), "{p:?}");
    }
}

#[test]
fn arguments_resolve_variables() {
    let s = launch(&main_cfg(json!({"programArgs": "--config=${workspaceFolder}/conf --t ${env:TOKEN}", "typeOptions": {"classpath": "${env:CP}", "mainClass": "a.B"}})));
    assert_eq!(s.args[1], Word(vec![Seg::Env("CP".into())]));
    assert_eq!(s.args[2], Word::lit("a.B"));
    assert_eq!(s.args[3], Word::lit("--config=/ws/conf"));
    assert_eq!(s.args[5], Word(vec![Seg::Env("TOKEN".into())]));
    let s = launch(&cfg(json!({"programArgs": "--a=${env:A}"})));
    assert_eq!(s.args[2], Word(vec![Seg::Lit("-Dexec.args=--a=".into()), Seg::Env("A".into())]));
}

// ---- buildCommand (custom modes) ----

#[test]
fn maven_custom_passes_the_raw_tail() {
    let s = launch(&custom_cfg("maven-custom", "clean verify -DskipTests", json!({})));
    assert_eq!((s.program, s.args), (Word::lit("mvn"), lits(&["clean", "verify", "-DskipTests"])));
    let s = launch_on(&custom_cfg("maven-custom", "clean verify", json!({})), Platform::Windows);
    assert_eq!(s.program, Word::lit("mvn.cmd"));
    let s = launch(&custom_cfg("maven-custom", "verify", json!({"typeOptions": {"mavenPath": "/opt/maven"}})));
    assert_eq!(s.program, Word::lit("/opt/maven/bin/mvn"));
}

#[test]
fn gradle_custom_preserves_quoted_values() {
    let tail = ":systemtest:systemtestDev --tests \"com.example.pkg.*Test\"";
    let s = launch(&custom_cfg("gradle-custom", tail, json!({})));
    assert_eq!(s.program, Word::lit("./gradlew"));
    assert_eq!(s.args, lits(&[":systemtest:systemtestDev", "--tests", "com.example.pkg.*Test"]));
    let s = launch_on(&custom_cfg("gradle-custom", tail, json!({})), Platform::Windows);
    assert_eq!(s.program, Word::lit(".\\gradlew.bat"));
    let s = launch(&custom_cfg("gradle-custom", ":test", json!({"typeOptions": {"gradleCommand": "gradle", "gradlePath": "/opt/gradle"}})));
    assert_eq!(s.program, Word::lit("/opt/gradle/bin/gradle"));
}

#[test]
fn gradle_custom_ignores_main_class_program_args_and_vm_args() {
    let s = launch(&custom_cfg("gradle-custom", ":test", json!({"programArgs": "--dropped", "vmArgs": "-Xmx2g -also-dropped", "typeOptions": {"mainClass": "Ignored"}})));
    assert_eq!(s.args, lits(&[":test"]));
}

#[test]
fn custom_modes_run_in_the_project_dir_and_resolve_variables() {
    // `buildCwd` of ExecutionService only knows the maven and gradle modes.
    let s = launch(&custom_cfg("gradle-custom", ":test", json!({"typeOptions": {"buildRoot": "/ws"}})));
    assert_eq!(s.cwd, Word::lit("/ws/backend"));
    let s = launch(&custom_cfg("maven-custom", "-f ${workspaceFolder}/pom.xml ${env:GOAL}", json!({})));
    assert_eq!(s.args[1], Word::lit("/ws/pom.xml"));
    assert_eq!(s.args[2], Word(vec![Seg::Env("GOAL".into())]));
}

// ---- prepareLaunch (env) ----

#[test]
fn color_output_sets_force_color_for_every_mode() {
    for c in [cfg(json!({})), gradle_cfg(json!({})), main_cfg(json!({})), custom_cfg("maven-custom", "v", json!({})), custom_cfg("gradle-custom", ":t", json!({}))] {
        let mut v = c.to_value();
        v["typeOptions"]["colorOutput"] = json!(true);
        let s = launch(&RunConfig::from_value(v).unwrap());
        assert_eq!(env_of(&s, "FORCE_COLOR"), Some(Word::lit("1")));
        assert_eq!(env_of(&s, "CLICOLOR_FORCE"), Some(Word::lit("1")));
        assert_eq!(env_of(&s, "SPRING_OUTPUT_ANSI_ENABLED"), None);
    }
    let s = launch(&cfg(json!({})));
    assert_eq!(env_of(&s, "FORCE_COLOR"), None, "colorOutput unset");
}

#[test]
fn jdk_path_flows_to_java_home_and_path() {
    for c in [cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}})), main_cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}})), gradle_cfg(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}}))] {
        let s = launch(&c);
        assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/opt/jdk-21")));
        assert_eq!(s.path_prepend, vec![Word::lit("/opt/jdk-21/bin")]);
        assert!(s.env.iter().all(|(k, _)| k != "PATH"));
    }
    let s = launch_on(&cfg(json!({"typeOptions": {"jdkPath": "C:\\Program Files\\Java\\jdk-21"}})), Platform::Windows);
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("C:\\Program Files\\Java\\jdk-21")));
    assert_eq!(s.path_prepend, vec![Word::lit("C:\\Program Files\\Java\\jdk-21\\bin")]);
    let text = crate::launch::render_script(&s, "t", Platform::Windows);
    assert!(text.contains("$env:PATH = 'C:\\Program Files\\Java\\jdk-21\\bin' + ';' + $env:PATH"), "{text}");
    assert!(text.contains("& 'mvn.cmd' 'exec:java' '-Dexec.mainClass=com.example.Main'"), "{text}");
    let s = launch(&cfg(json!({})));
    assert!(env_of(&s, "JAVA_HOME").is_none() && s.path_prepend.is_empty());
}

#[test]
fn no_rebuild_watcher_and_no_recompute_on_run() {
    let mut v = main_cfg(json!({})).to_value();
    v["typeOptions"]["rebuildOnSave"] = json!(true);
    v["typeOptions"]["recomputeClasspathOnRun"] = json!(true);
    let c = RunConfig::from_value(v).unwrap();
    assert!(Java.watch_launch(&c, &ctx_for(Platform::Mac)).is_none());
    let host = MockHost::install();
    host.set_project_root(Some("/ws"));
    let project = host.invocation().project().unwrap();
    assert_eq!(Java.prepare(&project, &c, &ctx_for(Platform::Mac)), Ok(None));
}

// ---- validate (JavaTypeOptionsSchema) ----

fn err(k: &str, m: &str) -> FieldError {
    FieldError { field_key: format!("typeOptions.{k}"), message: m.to_string() }
}

#[test]
fn validate_main_class_classpath_and_custom_args() {
    assert!(Java.validate(&cfg(json!({}))).is_empty());
    assert!(Java.validate(&gradle_cfg(json!({"typeOptions": {"mainClass": ""}}))).is_empty(), "gradle reads the class from build.gradle");
    assert_eq!(Java.validate(&cfg(json!({"typeOptions": {"mainClass": " "}}))), vec![err("mainClass", "mainClass is required for maven launch")]);
    assert_eq!(
        Java.validate(&main_cfg(json!({"typeOptions": {"mainClass": "", "classpath": " "}}))),
        vec![err("mainClass", "mainClass is required for java-main launch"), err("classpath", "classpath is required for java-main launch")]
    );
    assert_eq!(Java.validate(&custom_cfg("maven-custom", "  ", json!({}))), vec![err("customArgs", "customArgs is required for maven-custom launch")]);
    assert_eq!(Java.validate(&custom_cfg("gradle-custom", "", json!({"typeOptions": {"mainClass": ""}}))), vec![err("customArgs", "customArgs is required for gradle-custom launch")]);
    assert!(Java.validate(&custom_cfg("gradle-custom", ":test", json!({"typeOptions": {"mainClass": ""}}))).is_empty());
}

#[test]
fn validate_rejects_unknown_values() {
    let e = Java.validate(&cfg(json!({"typeOptions": {"launchMode": "ant"}})));
    assert_eq!(e[0].field_key, "typeOptions.launchMode");
    let e = gradle_cfg(json!({"typeOptions": {"gradleCommand": "gradlew"}}));
    assert_eq!(Java.validate(&e)[0].field_key, "typeOptions.gradleCommand");
    let e = Java.validate(&cfg(json!({"typeOptions": {"buildTool": "ant"}})));
    assert_eq!(e[0].field_key, "typeOptions.buildTool");
    let e = Java.validate(&cfg(json!({"typeOptions": {"debugPort": 70000}})));
    assert_eq!(e[0].field_key, "typeOptions.debugPort");
    assert!(Java.validate(&cfg(json!({"typeOptions": {"debugPort": 5005}}))).is_empty());
    assert!(Java.launch(&cfg(json!({"typeOptions": {"launchMode": "ant"}})), &ctx_for(Platform::Mac)).is_err());
}

// ---- real shell ----

/// Runs the rendered script with /bin/sh against a fake Maven install and JDK.
#[test]
fn script_really_runs_maven_exec_java_from_the_build_root_with_the_jdk() {
    let _host = MockHost::install();
    let dir = std::env::temp_dir().join(format!("rcm-java-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["maven/bin", "jdk/bin", "ws/backend"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let fake = |path: &std::path::Path, body: &str| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    fake(&dir.join("maven/bin/mvn"), "#!/bin/sh\nfor a in \"$@\"; do echo \"arg=$a\"; done\necho \"pwd=$(basename \"$PWD\") home=$(basename \"$JAVA_HOME\") java=$(command -v java) color=$FORCE_COLOR\"\n");
    fake(&dir.join("jdk/bin/java"), "#!/bin/sh\n");
    let d = |s: &str| dir.join(s).to_string_lossy().into_owned();
    let c = cfg(json!({"programArgs": "--a=1 \"--b=x y\"", "typeOptions": {"mavenPath": d("maven"), "jdkPath": d("jdk"), "buildRoot": d("ws"), "colorOutput": true}}));
    let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: d("ws"), workspace_folder_name: "ws".into(), platform: Platform::Mac };
    let spec = Java.launch(&c, &ctx).unwrap();
    let script = dir.join("run.sh");
    std::fs::write(&script, crate::launch::render_script(&spec, "t", Platform::Mac)).unwrap();
    let out = std::process::Command::new("/bin/sh").arg(&script).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(text.lines().collect::<Vec<_>>()[..3], ["arg=exec:java", "arg=-Dexec.mainClass=com.example.Main", "arg=-Dexec.args=--a=1 --b=x y"]);
    assert!(text.contains(&format!("pwd=ws home=jdk java={} color=1", d("jdk/bin/java"))), "{text}");
}

// ---- editor actions ----

fn shell_host(answer: impl Fn(&str) -> ProcessOutput + 'static) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    host.on_process("sh", move |args, _| Ok(answer(args.last().unwrap())));
    host
}

fn out(status: i32, stdout: &str, stderr: &str) -> ProcessOutput {
    ProcessOutput { status: Some(status), stdout: stdout.into(), stderr: stderr.into() }
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Option<Vec<Value>> {
    Java.editor_actions().unwrap().on_message(cmd, &msg, s)
}

#[test]
fn recompute_classpath_action_replies_the_classpath() {
    let host = shell_host(|_| out(0, "/m2/a.jar\n", ""));
    host.add_file("backend/pom.xml", "<project/>");
    let mut s = EditorSession::new(crate::editor::Mode::Create, "java", "/ws", "backend");
    let c = main_cfg(json!({})).to_value();
    let r = act("recomputeClasspath", json!({"cmd": "recomputeClasspath", "config": c}), &mut s).unwrap();
    assert_eq!(r, vec![json!({"cmd": "classpathComputed", "classpath": "/ws/backend/target/classes:/m2/a.jar"})]);
}

#[test]
fn recompute_classpath_action_reports_failures() {
    let host = shell_host(|_| out(1, "", "no mvn"));
    host.add_file("backend/pom.xml", "<project/>");
    let mut s = EditorSession::new(crate::editor::Mode::Create, "java", "/ws", "backend");
    let r = act("recomputeClasspath", json!({"config": main_cfg(json!({})).to_value()}), &mut s).unwrap();
    assert!(r[0]["message"].as_str().unwrap().starts_with("Classpath recompute failed: "), "{r:?}");
}

#[test]
fn validate_project_path_action() {
    let host = shell_host(|_| out(0, "", ""));
    host.add_file("backend/pom.xml", "<project/>");
    let mut s = EditorSession::new(crate::editor::Mode::Create, "java", "/ws", "backend");
    let r = act("validateProjectPath", json!({"fieldKey": "projectPath", "projectPath": "backend", "buildTool": "either"}), &mut s).unwrap();
    assert_eq!(r, vec![json!({"cmd": "projectPathValidated", "fieldKey": "projectPath", "ok": true})]);
    assert_eq!(act("detectPort", json!({}), &mut s), None, "the Java form has no port detection");
    assert_eq!(act("loadTasks", json!({}), &mut s), None);
}

#[test]
fn registered_for_java() {
    let a = crate::adapters::adapter("java").unwrap();
    assert_eq!((a.kind(), a.label()), ("java", "Java Application"));
    assert!(a.needs_folder_pick());
    assert!(a.editor_actions().is_some());
}

// ---- debug (`prepareLaunch({ debug: true })`) ----

fn debug_on(c: &RunConfig) -> LaunchSpec {
    let _h = openidea_plugin::mock::MockHost::install();
    Java.debug_launch(c, &ctx_for(Platform::Mac)).expect("a debug branch").unwrap()
}

#[test]
fn debug_maven_appends_the_agent_to_maven_opts() {
    for mode in ["maven", "maven-custom"] {
        let c = cfg(json!({"typeOptions": {"launchMode": mode, "customArgs": "exec:java", "debugPort": 6006}}));
        let s = debug_on(&c);
        let opts = s.env.iter().find(|(k, _)| k == "MAVEN_OPTS").map(|(_, v)| v.clone()).expect("MAVEN_OPTS");
        assert_eq!(opts, Word(vec![Seg::Env("MAVEN_OPTS".into()), Seg::Lit(" -agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:6006".into())]));
        assert!(s.files.is_empty());
    }
}

#[test]
fn debug_gradle_targets_every_java_exec_task() {
    let c = cfg(json!({"typeOptions": {"launchMode": "gradle", "buildTool": "gradle"}}));
    let s = debug_on(&c);
    let (path, text) = s.files.first().expect("the init script");
    assert!(text.contains("it instanceof JavaExec"), "{text}");
    assert_eq!(&s.args[..2], &[Word::lit("--init-script"), Word::lit(path)]);
    assert!(s.env.iter().all(|(k, _)| k != "MAVEN_OPTS"));
}

#[test]
fn debug_java_main_puts_the_agent_first() {
    let c = cfg(json!({"vmArgs": "-Xss2m", "typeOptions": {"launchMode": "java-main", "mainClass": "a.B", "classpath": "c"}}));
    let s = debug_on(&c);
    assert_eq!(s.args[0], Word::lit("-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:5005"));
    assert_eq!(s.args[1], Word::lit("-Xss2m"));
}
