//! Launch, validation, detection and the editor's `loadTasks`. Ports of
//! `test/GradleTaskAdapter.build.test.ts` (`buildCommand`, `detect`, `prepareLaunch`, metadata) plus
//! the `buildCwd` of `ExecutionService.ts`. TS `/proj` is the project folder `proj` of a project
//! rooted at `/ws`; the parser tests (`discoverGradleTasks.test.ts`) live in `tests_discover.rs`.

use openidea_plugin::mock::MockHost;
use openidea_plugin::{ProcessOutput, SdkInfo};
use serde_json::{json, Value};

use super::*;
use crate::adapters::java_shared::discover::DiscoverError;
use crate::util::platform::{self, Platform};

fn cfg(overrides: Value) -> RunConfig {
    let mut to = json!({"task": "dropAll", "gradleCommand": "./gradlew", "jdkPath": "", "gradlePath": "", "buildRoot": ""});
    if let Some(o) = overrides.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in o {
            to[k] = v.clone();
        }
    }
    let mut c = json!({"id": "ffffffff-1111-2222-3333-444444444444", "name": "x", "type": "gradle-task", "projectPath": "",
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
    GradleTask.launch(c, &ctx_for(p)).unwrap()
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
fn wraps_a_single_word_task_with_console_plain() {
    let s = launch(&cfg(json!({"typeOptions": {"task": "dropAll"}})));
    assert_eq!(s.program, Word::lit("./gradlew"));
    assert_eq!(s.args, lits(&["--console=plain", "dropAll"]));
    // PowerShell runs a program of the current directory only with an explicit `.\`.
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).program, Word::lit(".\\gradlew.bat"));
}

#[test]
fn uses_system_gradle_when_gradle_command_is_gradle() {
    let c = cfg(json!({"typeOptions": {"gradleCommand": "gradle"}}));
    assert_eq!(launch(&c).program, Word::lit("gradle"));
    assert_eq!(launch_on(&c, Platform::Windows).program, Word::lit("gradle.bat"));
}

#[test]
fn uses_the_gradle_path_binary_when_set() {
    let c = cfg(json!({"typeOptions": {"gradleCommand": "gradle", "gradlePath": "/opt/gradle/gradle-8.5"}}));
    assert_eq!(launch(&c).program, Word::lit("/opt/gradle/gradle-8.5/bin/gradle"));
    let c = cfg(json!({"typeOptions": {"gradleCommand": "gradle", "gradlePath": "C:\\gradle\\gradle-8.5\\"}}));
    assert_eq!(launch_on(&c, Platform::Windows).program, Word::lit("C:\\gradle\\gradle-8.5\\bin\\gradle.bat"));
}

#[test]
fn the_wrapper_ignores_the_gradle_path() {
    let c = cfg(json!({"typeOptions": {"gradleCommand": "./gradlew", "gradlePath": "/opt/gradle/gradle-8.5"}}));
    assert_eq!(launch(&c).program, Word::lit("./gradlew"));
}

#[test]
fn preserves_a_quoted_tests_argument() {
    let s = launch(&cfg(json!({"typeOptions": {"task": ":systemtest:test --tests \"com.example.*IT\""}})));
    assert_eq!(s.args, lits(&["--console=plain", ":systemtest:test", "--tests", "com.example.*IT"]));
}

#[test]
fn chained_tasks() {
    let s = launch(&cfg(json!({"typeOptions": {"task": "clean build -x test"}})));
    assert_eq!(s.args, lits(&["--console=plain", "clean", "build", "-x", "test"]));
}

#[test]
fn a_missing_gradle_command_means_the_wrapper() {
    let mut v = cfg(json!({})).to_value();
    v["typeOptions"].as_object_mut().unwrap().remove("gradleCommand");
    assert_eq!(launch(&RunConfig::from_value(v).unwrap()).program, Word::lit("./gradlew"));
}

#[test]
fn variables_resolve_in_the_task() {
    let s = launch(&cfg(json!({"typeOptions": {"task": "build -Pdir=${workspaceFolder}/out -Pwho=${env:WHO}"}})));
    assert_eq!(s.args[2], Word::lit("-Pdir=/ws/out"));
    assert_eq!(s.args[3].render(Platform::Mac), "'-Pwho='\"${WHO}\"");
}

#[test]
fn program_and_vm_args_are_not_passed() {
    let s = launch(&cfg(json!({"programArgs": "--foo", "vmArgs": "-Xmx1g"})));
    assert_eq!(s.args, lits(&["--console=plain", "dropAll"]));
}

/// The one Gradle Task entry of the user's large multi-module project (`.vscode/run.json` of the
/// repository the port was written for), verbatim: it must launch as the TS extension launched it.
#[test]
fn a_real_configuration_launches() {
    let c = RunConfig::from_value(json!({"id": "90d7e1b0-a3ac-4bc9-a994-24db36c17e33", "name": "Clear Checksums", "projectPath": "", "workspaceFolder": "zebra",
        "env": {}, "closeTerminalOnExit": true, "programArgs": "", "vmArgs": "", "type": "gradle-task",
        "typeOptions": {"task": "data:clearChecksums", "gradleCommand": "./gradlew", "jdkPath": "/Users/Sebastian-Gross/.sdkman/candidates/java/current",
            "gradlePath": "/opt/gradle/gradle-7.6.2", "buildRoot": "", "colorOutput": true}})).unwrap();
    assert!(GradleTask.validate(&c).is_empty());
    let s = launch(&c);
    assert_eq!((s.cwd.clone(), s.program.clone()), (Word::lit("/ws"), Word::lit("./gradlew")));
    assert_eq!(s.args, lits(&["--console=plain", "data:clearChecksums"]));
    let script = crate::launch::render_script(&s, "Clear Checksums", Platform::Mac);
    assert_eq!(
        script,
        "#!/bin/sh\n# Clear Checksums\ncd '/ws' || exit 1\nexport JAVA_HOME='/Users/Sebastian-Gross/.sdkman/candidates/java/current'\n\
         export FORCE_COLOR='1'\nexport CLICOLOR_FORCE='1'\n\
         export PATH='/Users/Sebastian-Gross/.sdkman/candidates/java/current/bin':\"$PATH\"\nexec './gradlew' '--console=plain' 'data:clearChecksums'\n"
    );
}

// ---- cwd: `buildCwd` of ExecutionService.ts knows only the project path for this type ----

#[test]
fn cwd_is_the_project_path_not_the_build_root() {
    assert_eq!(launch(&cfg(json!({}))).cwd, Word::lit("/ws"));
    assert_eq!(launch(&cfg(json!({"projectPath": "backend"}))).cwd, Word::lit("/ws/backend"));
    assert_eq!(launch_on(&cfg(json!({"projectPath": "backend"})), Platform::Windows).cwd, Word::lit("C:\\ws\\backend"));
    // The build root only scopes task discovery in the editor; the task runs where the user put it.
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
    assert!(GradleTask.watch_launch(&c, &ctx_for(Platform::Mac)).is_none());
}

// ---- validation (GradleTaskTypeOptionsSchema) ----

fn errors(c: &RunConfig) -> Vec<(String, String)> {
    GradleTask.validate(c).into_iter().map(|e| (e.field_key, e.message)).collect()
}

#[test]
fn a_task_is_required() {
    assert!(errors(&cfg(json!({}))).is_empty());
    for blank in ["", "   "] {
        assert_eq!(
            errors(&cfg(json!({"typeOptions": {"task": blank}}))),
            [("typeOptions.task".to_string(), "task is required — at least one Gradle task name".to_string())]
        );
    }
}

#[test]
fn the_gradle_command_is_an_enum() {
    let e = errors(&cfg(json!({"typeOptions": {"gradleCommand": "sh"}})));
    assert_eq!(e.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["typeOptions.gradleCommand"]);
    assert!(errors(&cfg(json!({"typeOptions": {"gradleCommand": "gradle"}}))).is_empty());
}

// ---- metadata ----

#[test]
fn registered_without_a_folder_pick() {
    let a = crate::adapters::adapter("gradle-task").unwrap();
    assert_eq!((a.kind(), a.label()), ("gradle-task", "Gradle Task"));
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
    GradleTask.detect(&host.invocation().project().unwrap(), folder)
}

fn is_detected(d: &Detection) -> bool {
    d.context.as_object().is_some_and(|c| !c.is_empty())
}

#[test]
fn not_detected_without_a_gradle_build_file() {
    let h = host_with(&[]);
    let d = detect(&h, "proj");
    assert!(!is_detected(&d));
    assert_eq!(d.defaults["type"], "gradle-task");
    assert_eq!(d.defaults["typeOptions"], json!({"task": "", "gradleCommand": "./gradlew", "colorOutput": true}));
    assert!(d.pending.is_empty());
}

#[test]
fn matches_build_gradle_even_on_spring_boot_projects() {
    let h = host_with(&[("proj/build.gradle", "plugins { id \"org.springframework.boot\" version \"3.2.0\" }")]);
    let d = detect(&h, "proj");
    assert!(is_detected(&d));
    assert_eq!(d.defaults["type"], "gradle-task");
}

#[test]
fn matches_the_other_build_files_too() {
    for f in ["build.gradle.kts", "gradlew", "settings.gradle", "settings.gradle.kts"] {
        let h = host_with(&[(&format!("proj/{f}"), "x")]);
        assert!(is_detected(&detect(&h, "proj")), "{f}");
    }
}

#[test]
fn a_module_is_detected_through_the_settings_of_its_parent() {
    for f in ["settings.gradle", "settings.gradle.kts", "gradlew"] {
        let h = host_with(&[(&format!("{f}"), "x")]);
        assert!(is_detected(&detect(&h, "api")), "{f}");
    }
    // Only one level up, and only those three files.
    let h = host_with(&[("build.gradle", "x")]);
    assert!(!is_detected(&detect(&h, "api")));
    let h = host_with(&[("settings.gradle", "x")]);
    assert!(!is_detected(&detect(&h, "a/b")));
}

#[test]
fn defaults_and_context_have_the_keys_of_the_ts_adapter() {
    let h = host_with(&[("proj/build.gradle", "x")]);
    let d = detect(&h, "proj");
    assert_eq!(
        d.defaults,
        json!({"type": "gradle-task", "typeOptions": {"task": "", "gradleCommand": "gradle", "jdkPath": "", "gradlePath": "", "buildRoot": "", "colorOutput": true}})
    );
    let keys: Vec<&str> = d.context.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["gradleCommand", "jdks", "gradleInstalls", "buildRoot", "loadedTasks"]);
    assert_eq!(d.context["buildRoot"], "/ws/proj");
    assert_eq!(d.context["loadedTasks"], json!([]));
    assert_eq!(d.pending, ["typeOptions.jdkPath", "typeOptions.gradlePath"]);
}

#[test]
fn the_wrapper_of_the_gradle_root_wins() {
    let h = host_with(&[("settings.gradle", "x"), ("gradlew", "x"), ("api/build.gradle", "x")]);
    let d = detect(&h, "api");
    assert_eq!(d.context["gradleCommand"], "./gradlew");
    assert_eq!(d.defaults["typeOptions"]["gradleCommand"], "./gradlew");
    assert_eq!(d.context["buildRoot"], "/ws");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "/ws");
    // A wrapper in the module itself counts too.
    let h = host_with(&[("api/gradlew", "x"), ("api/build.gradle", "x")]);
    assert_eq!(detect(&h, "api").context["gradleCommand"], "./gradlew");
}

#[test]
fn the_project_root_as_folder() {
    let h = host_with(&[("build.gradle", "x"), ("gradlew", "x")]);
    let d = detect(&h, "");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "");
    assert_eq!(d.context["buildRoot"], "/ws");
}

// ---- tools, streaming, golden ----

fn sdk(kind: &str, path: &str, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo { kind: kind.into(), name: kind.into(), path: path.into(), version: version.map(Into::into), source: "idea".into(), home: None, active }
}

fn fixture_host() -> MockHost {
    let h = host_with(&[]);
    macro_rules! fx {
        ($($p:literal),*) => {
            $( h.add_file(concat!("demo/", $p), include_str!(concat!("../../../tests/fixtures/gradle-task/demo/", $p))); )*
        };
    }
    fx!("settings.gradle", "gradlew", "build.gradle", "api/build.gradle");
    h.set_sdks(vec![
        sdk("jdk", "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home", Some("21.0.2"), true),
        sdk("maven", "/opt/homebrew/opt/maven/libexec", Some("3.9.6"), false),
    ]);
    let d = "/Users/u/.gradle/wrapper/dists";
    let answers: Vec<(String, String)> = vec![
        ("env".into(), "HOME=/Users/u\n".into()),
        (format!("ls -1A -- '{d}' 2>/dev/null"), "gradle-8.5-bin\n".into()),
        (format!("ls -1A -- '{d}/gradle-8.5-bin' 2>/dev/null"), "abc\n".into()),
        (format!("ls -1A -- '{d}/gradle-8.5-bin/abc' 2>/dev/null"), "gradle-8.5\n".into()),
    ];
    h.on_process("sh", move |args, _| {
        let script = args.last().unwrap();
        Ok(match answers.iter().find(|(k, _)| k == script) {
            Some((_, v)) => ProcessOutput { status: Some(0), stdout: v.clone(), stderr: String::new() },
            None => ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() },
        })
    });
    h
}

fn run_slow(h: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    GradleTask.detect_slow(&h.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

#[test]
fn slow_detection_streams_jdks_then_versions_then_gradle_installs_only() {
    let h = fixture_host();
    let p = run_slow(&h, "demo/api");
    assert_eq!(p.len(), 3);
    assert_eq!(p[0].defaults_patch, Some(json!({"typeOptions": {"jdkPath": "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"}})));
    assert_eq!(p[1].resolved, ["typeOptions.jdkPath"]);
    assert_eq!(p[2].resolved, ["typeOptions.gradlePath"]);
    assert_eq!(p[2].context_patch, json!({"gradleInstalls": ["/Users/u/.gradle/wrapper/dists/gradle-8.5-bin/abc/gradle-8.5"]}));
    assert_eq!(
        p[2].defaults_patch,
        Some(json!({"typeOptions": {"gradlePath": "/Users/u/.gradle/wrapper/dists/gradle-8.5-bin/abc/gradle-8.5"}}))
    );
}

#[test]
fn slow_detection_bails_without_a_gradle_build() {
    let h = host_with(&[("proj/pom.xml", "<project/>")]);
    assert!(run_slow(&h, "proj").is_empty());
}

/// The editor's context after detection and every streaming patch.
#[test]
fn gradle_task_context_golden() {
    let h = fixture_host();
    let mut ctx = detect(&h, "demo/api").context;
    for p in run_slow(&h, "demo/api") {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let keys: Vec<&str> = ctx.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["gradleCommand", "jdks", "gradleInstalls", "buildRoot", "loadedTasks"]);
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/gradle-task.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}

// ---- editor messages ----

const TASKS_OUT: &str = "
> Task :tasks

Build tasks
-----------
assemble - Assembles the outputs of this project.

Other tasks
-----------
:api:test - Runs the tests
";

fn session(kind_folder: &str) -> EditorSession {
    EditorSession::new(crate::editor::Mode::Create, "gradle-task", "/ws", kind_folder)
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Option<Vec<Value>> {
    GradleTask.editor_actions().unwrap().on_message(cmd, &msg, s)
}

fn answering(h: &MockHost, status: i32, stdout: &str, stderr: &str) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (s, out, err) = (seen.clone(), stdout.to_string(), stderr.to_string());
    h.on_process("sh", move |args, _| {
        s.borrow_mut().push(args.last().unwrap().clone());
        Ok(ProcessOutput { status: Some(status), stdout: out.clone(), stderr: err.clone() })
    });
    seen
}

fn load(overrides: Value, s: &mut EditorSession) -> Vec<Value> {
    act("loadTasks", json!({"config": cfg(overrides).to_value()}), s).unwrap()
}

fn kinds(replies: &[Value]) -> Vec<&str> {
    replies.iter().map(|r| r["cmd"].as_str().unwrap()).collect()
}

#[test]
fn load_tasks_posts_task_list() {
    let h = host_with(&[("build.gradle", "x")]);
    let seen = answering(&h, 0, TASKS_OUT, "");
    let mut s = session("");
    let r = load(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    let tasks = json!([
        {"group": "Build tasks", "name": "assemble", "description": "Assembles the outputs of this project."},
        {"group": "Other tasks", "name": ":api:test", "description": "Runs the tests"},
    ]);
    assert_eq!(r[0]["kind"], "gradle-task");
    assert_eq!(r[0]["context"]["loadedTasks"], tasks);
    assert_eq!(s.context["loadedTasks"], tasks, "kept in the session for later schema rebuilds");
    // The script: in the project, JAVA_HOME of the form, the discovery command line.
    let script = seen.borrow()[0].clone();
    assert!(script.contains("cd '/ws' || exit 1"), "{script}");
    assert!(script.contains("export JAVA_HOME='/opt/jdk-21'"), "{script}");
    assert!(script.ends_with("exec './gradlew' '-q' '--console=plain' 'tasks' '--all'\n"), "{script}");
    // A progress task, watched through `host::start`, never one blocking call.
    assert_eq!(h.tasks().len(), 1);
    assert_eq!(crate::util::calls::count("start"), 1);
}

#[test]
fn load_tasks_runs_in_the_build_root_or_the_project_and_with_the_chosen_binary() {
    let h = host_with(&[]);
    let seen = answering(&h, 0, TASKS_OUT, "");
    let mut s = session("");
    load(json!({"projectPath": "backend", "typeOptions": {"gradleCommand": "gradle", "gradlePath": "/opt/gradle/gradle-8.5"}}), &mut s);
    load(json!({"projectPath": "backend", "typeOptions": {"buildRoot": "/git/demo"}}), &mut s);
    let seen = seen.borrow();
    assert!(seen[0].contains("cd '/ws/backend' || exit 1"), "{}", seen[0]);
    assert!(seen[0].ends_with("exec '/opt/gradle/gradle-8.5/bin/gradle' '-q' '--console=plain' 'tasks' '--all'\n"), "{}", seen[0]);
    assert!(seen[1].contains("cd '/git/demo' || exit 1"), "{}", seen[1]);
}

#[test]
fn load_tasks_on_windows_runs_the_wrapper_bat() {
    let h = MockHost::install().with_capabilities(&["project.read", "process:powershell"]);
    platform::set_for_test(Platform::Windows);
    let seen = {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (s, out) = (seen.clone(), TASKS_OUT.to_string());
        h.on_process("powershell", move |args, _| {
            s.borrow_mut().push(args.last().unwrap().clone());
            Ok(ProcessOutput { status: Some(0), stdout: out.clone(), stderr: String::new() })
        });
        seen
    };
    h.set_project_root(Some("C:\\ws"));
    let mut s = EditorSession::new(crate::editor::Mode::Create, "gradle-task", "C:\\ws", "");
    let r = load(json!({}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    let script = seen.borrow()[0].clone();
    assert!(script.contains("Set-Location -LiteralPath 'C:\\ws'"), "{script}");
    assert!(script.contains("& '.\\gradlew.bat' '-q' '--console=plain' 'tasks' '--all'"), "{script}");
}

#[test]
fn a_cold_daemon_that_outlasts_the_cap_is_a_clear_error_not_a_crash() {
    let h = host_with(&[]);
    // One minute per poll: the 180 s cap is reached on the third poll.
    let killed = crate::proc::test::hanging(60_000, "Starting a Gradle Daemon (subsequent builds will be faster)\n");
    let mut s = session("");
    let r = load(json!({}), &mut s);
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert!(killed.get(), "the process is killed");
    assert_eq!(kinds(&r), ["error", "schemaUpdate"], "the page's busy state clears");
    let msg = r[0]["message"].as_str().unwrap();
    assert!(msg.starts_with("Load failed: ./gradlew did not finish within 180s."), "{msg}");
    assert!(msg.contains("click the button again"), "{msg}");
    assert!(msg.contains("Starting a Gradle Daemon"), "{msg}");
    assert!(s.context.get("loadedTasks").is_none_or(|t| t.as_array().is_some_and(Vec::is_empty)));
    let errs: Vec<String> = h.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Error).map(|n| n.body).collect();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].starts_with("Loading Gradle tasks failed: ./gradlew did not finish within 180s."), "{}", errs[0]);
}

#[test]
fn a_failing_gradle_shows_why_and_changes_nothing() {
    let h = host_with(&[]);
    answering(&h, 1, "", "FAILURE: Build failed with an exception.\n* What went wrong:\nProject directory is not part of the build\n");
    let mut s = session("");
    let r = load(json!({}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate", "error"]);
    let msg = r[1]["message"].as_str().unwrap();
    assert!(msg.starts_with("No tasks returned from Gradle (exit 1)."), "{msg}");
    assert!(msg.contains("Project directory is not part of the build"), "{msg}");
    assert!(h.notifications().iter().any(|n| n.level == openidea_plugin::NotificationLevel::Warning));
}

#[test]
fn an_empty_listing_warns_like_the_ts_extension() {
    let h = host_with(&[]);
    answering(&h, 0, "nothing relevant here", "");
    let mut s = session("");
    let r = load(json!({}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate", "error"]);
    assert_eq!(r[1]["message"], "No tasks returned from Gradle. See the plugin log.");
    let warned: Vec<String> = h.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Warning).map(|n| n.body).collect();
    assert_eq!(warned.len(), 1);
    assert!(warned[0].starts_with("No Gradle tasks returned."), "{}", warned[0]);
}

#[test]
fn a_cancelled_load_only_clears_the_busy_state() {
    let h = host_with(&[]);
    let r = failure_replies(&session(""), "Gradle tasks", &DiscoverError::Cancelled);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert!(h.notifications().is_empty());
}

#[test]
fn a_huge_listing_is_trimmed_to_fit_the_page_message() {
    let h = host_with(&[]);
    let mut out = String::from("\nOther tasks\n-----------\n");
    for i in 0..9000 {
        out.push_str(&format!(":module{i}:someRatherLongTaskName - A description that is long enough to matter for the size of the message {i}\n"));
    }
    answering(&h, 0, &out, "");
    let mut s = session("");
    let r = load(json!({}), &mut s);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert!(r[0].to_string().len() <= 900_000, "{}", r[0].to_string().len());
    let n = r[0]["context"]["loadedTasks"].as_array().unwrap().len();
    assert!(n > 1000, "most tasks survive: {n}");
    assert!(h.notifications().iter().any(|n| n.body.contains("trimmed")), "the user is told");
}

#[test]
fn other_messages_are_handled_or_ignored() {
    let h = host_with(&[("pom.xml", "x")]);
    let _ = h;
    let mut s = session("");
    assert_eq!(act("recomputeClasspath", json!({}), &mut s), None);
    assert_eq!(act("detectPort", json!({}), &mut s), None);
    let r = act("validateProjectPath", json!({"fieldKey": "projectPath", "projectPath": "", "buildTool": "gradle"}), &mut s).unwrap();
    assert_eq!(r[0]["cmd"], "projectPathValidated");
}

#[test]
fn a_project_that_is_not_open_is_reported() {
    let _h = host_with(&[]);
    let mut s = session("");
    s.root = "/elsewhere".into();
    let r = act("loadTasks", json!({"config": cfg(json!({})).to_value()}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["error"]);
}
