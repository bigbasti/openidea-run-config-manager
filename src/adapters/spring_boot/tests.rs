//! Launch, validation, legacy shapes, the rebuild watcher, recompute-on-run and the editor actions.
//! Ports of `test/SpringBootAdapter.test.ts` (buildCommand, prepareLaunch env), `test/SpringBootAdapter.javaMain.test.ts`
//! and `test/migrateSpringBoot.test.ts`. TS expectations of a shell-quoted argument (`'--x'`) are
//! the argument itself here: the launch script quotes every argument.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::ProcessOutput;
use serde_json::{json, Value};

use super::*;
use crate::util::platform::{self, Platform};
use crate::util::shell::{Seg, Word};

fn cfg_from(base_to: Value, overrides: Value) -> RunConfig {
    let mut to = base_to;
    if let Some(o) = overrides.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in o {
            to[k] = v.clone();
        }
    }
    let mut c = json!({
        "id": "bbbbbbbb-1111-2222-3333-444444444444", "name": "x", "type": "spring-boot",
        "projectPath": "backend", "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "",
        "typeOptions": to
    });
    for (k, v) in overrides.as_object().unwrap() {
        if k != "typeOptions" {
            c[k] = v.clone();
        }
    }
    RunConfig::from_value(c).unwrap()
}

/// `cfg()` of SpringBootAdapter.test.ts.
fn cfg(overrides: Value) -> RunConfig {
    cfg_from(
        json!({"launchMode": "maven", "buildTool": "maven", "gradleCommand": "./gradlew", "profiles": "", "mainClass": "",
               "classpath": "", "jdkPath": "", "module": "", "gradlePath": "", "mavenPath": "", "buildRoot": ""}),
        overrides,
    )
}

/// `cfg()` of SpringBootAdapter.javaMain.test.ts.
fn jm(overrides: Value) -> RunConfig {
    let mut o = overrides;
    if o.get("projectPath").is_none() {
        o["projectPath"] = json!("api");
    }
    cfg_from(
        json!({"launchMode": "java-main", "buildTool": "maven", "gradleCommand": "./gradlew", "profiles": "",
               "mainClass": "com.example.MyApp", "classpath": "target/classes:lib/*", "jdkPath": "", "module": "",
               "gradlePath": "", "mavenPath": "", "buildRoot": ""}),
        o,
    )
}

fn gradle(to: Value) -> Value {
    let mut t = json!({"launchMode": "gradle", "buildTool": "gradle"});
    for (k, v) in to.as_object().unwrap() {
        t[k] = v.clone();
    }
    json!({"typeOptions": t})
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch_on(c: &RunConfig, p: Platform) -> LaunchSpec {
    SpringBoot.launch(c, &ctx_for(p)).unwrap()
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

// ---- buildCommand (Maven) ----

#[test]
fn maven_basic_spring_boot_run() {
    let s = launch(&cfg(json!({})));
    assert_eq!(s.program, Word::lit("mvn"));
    assert_eq!(s.args, lits(&["spring-boot:run"]));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).program, Word::lit("mvn.cmd"));
}

#[test]
fn maven_adds_profiles() {
    let s = launch(&cfg(json!({"typeOptions": {"launchMode": "maven", "profiles": "dev,local"}})));
    assert!(s.args.contains(&Word::lit("-Dspring-boot.run.profiles=dev,local")));
}

#[test]
fn maven_adds_run_arguments_when_program_args_set() {
    let s = launch(&cfg(json!({"programArgs": "--server.port=8081"})));
    assert_eq!(s.args, lits(&["spring-boot:run", "-Dspring-boot.run.arguments=--server.port=8081"]));
    let s = launch(&cfg(json!({"programArgs": "--a=1 \"--b=x y\""})));
    assert_eq!(s.args[1], Word::lit("-Dspring-boot.run.arguments=--a=1 --b=x y"));
}

#[test]
fn maven_adds_jvm_arguments_when_vm_args_set() {
    let s = launch(&cfg(json!({"vmArgs": "-Xmx1g"})));
    assert!(s.args.contains(&Word::lit("-Dspring-boot.run.jvmArguments=-Xmx1g")));
    let s = launch(&cfg(json!({"vmArgs": "  -Xmx1g -Dx=1  ", "typeOptions": {"profiles": " dev "}})));
    assert_eq!(s.args, lits(&["spring-boot:run", "-Dspring-boot.run.profiles=dev", "-Dspring-boot.run.jvmArguments=-Xmx1g -Dx=1"]));
}

#[test]
fn maven_path_selects_the_install_per_platform() {
    let s = launch(&cfg(json!({"typeOptions": {"mavenPath": "/opt/maven/"}})));
    assert_eq!(s.program, Word::lit("/opt/maven/bin/mvn"));
    let s = launch_on(&cfg(json!({"typeOptions": {"mavenPath": "C:\\apache-maven-3.9.6\\"}})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\apache-maven-3.9.6\\bin\\mvn.cmd"));
}

#[test]
fn maven_runs_in_build_root_when_set_else_project_dir() {
    assert_eq!(launch(&cfg(json!({}))).cwd, Word::lit("/ws/backend"));
    assert_eq!(launch(&cfg(json!({"typeOptions": {"buildRoot": "/ws"}}))).cwd, Word::lit("/ws"));
    assert_eq!(launch_on(&cfg(json!({})), Platform::Windows).cwd, Word::lit("C:\\ws\\backend"));
}

// ---- buildCommand (Gradle) ----

#[test]
fn gradle_basic_wrapper_boot_run() {
    let s = launch(&cfg(gradle(json!({"profiles": ""}))));
    assert_eq!(s.program, Word::lit("./gradlew"));
    assert_eq!(s.args, lits(&["bootRun"]));
    assert_eq!(launch_on(&cfg(gradle(json!({}))), Platform::Linux).program, Word::lit("./gradlew"));
    assert_eq!(launch_on(&cfg(gradle(json!({}))), Platform::Windows).program, Word::lit(".\\gradlew.bat"));
}

#[test]
fn gradle_adds_args_with_profile_flag() {
    let s = launch(&cfg(gradle(json!({"profiles": "dev"}))));
    assert_eq!(s.args, lits(&["bootRun", "--args=--spring.profiles.active=dev"]));
}

#[test]
fn gradle_merges_program_args_into_args() {
    let mut o = gradle(json!({"profiles": "dev"}));
    o["programArgs"] = json!("--server.port=9090");
    let s = launch(&cfg(o));
    assert_eq!(s.args, lits(&["bootRun", "--args=--spring.profiles.active=dev --server.port=9090"]));
}

#[test]
fn gradle_system_binary_from_gradle_path_or_path() {
    let s = launch(&cfg(gradle(json!({"gradleCommand": "gradle", "gradlePath": "/opt/gradle/gradle-8.5/"}))));
    assert_eq!(s.program, Word::lit("/opt/gradle/gradle-8.5/bin/gradle"));
    let s = launch(&cfg(gradle(json!({"gradleCommand": "gradle"}))));
    assert_eq!(s.program, Word::lit("gradle"));
    let s = launch_on(&cfg(gradle(json!({"gradleCommand": "gradle", "gradlePath": "C:\\gradle-8.5"}))), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\gradle-8.5\\bin\\gradle.bat"));
    let s = launch_on(&cfg(gradle(json!({"gradleCommand": "gradle"}))), Platform::Windows);
    assert_eq!(s.program, Word::lit("gradle.bat"));
    // The wrapper wins over a gradlePath.
    let s = launch(&cfg(gradle(json!({"gradlePath": "/opt/gradle"}))));
    assert_eq!(s.program, Word::lit("./gradlew"));
}

#[test]
fn gradle_scopes_boot_run_to_the_module_of_the_build_root() {
    let s = launch(&cfg(gradle(json!({"buildRoot": "/ws"}))));
    assert_eq!((s.cwd, s.args), (Word::lit("/ws"), lits(&[":backend:bootRun"])));
    let mut o = gradle(json!({"buildRoot": "/ws"}));
    o["projectPath"] = json!("services/api");
    assert_eq!(launch(&cfg(o)).args, lits(&[":services:api:bootRun"]));
    let s = launch_on(&cfg(gradle(json!({"buildRoot": "C:\\ws"}))), Platform::Windows);
    assert_eq!((s.cwd, s.args), (Word::lit("C:\\ws"), lits(&[":backend:bootRun"])));
    // Root project, or no build root: plain bootRun in the project directory.
    let mut o = gradle(json!({"buildRoot": "/ws"}));
    o["projectPath"] = json!("");
    assert_eq!(launch(&cfg(o)).args, lits(&["bootRun"]));
    let s = launch(&cfg(gradle(json!({}))));
    assert_eq!((s.cwd, s.args), (Word::lit("/ws/backend"), lits(&["bootRun"])));
}

// ---- buildCommand (java-main) ----

#[test]
fn java_main_basic() {
    let s = launch(&jm(json!({})));
    assert_eq!(s.program, Word::lit("java"));
    assert_eq!(s.args, lits(&["-cp", "target/classes:lib/*", "com.example.MyApp"]));
    assert_eq!(launch_on(&jm(json!({})), Platform::Windows).program, Word::lit("java.exe"));
}

#[test]
fn java_main_uses_jdk_path_java() {
    assert_eq!(launch(&jm(json!({"typeOptions": {"jdkPath": "/opt/jdk-21"}}))).program, Word::lit("/opt/jdk-21/bin/java"));
    assert_eq!(launch(&jm(json!({"typeOptions": {"jdkPath": "/opt/jdk-21/"}}))).program, Word::lit("/opt/jdk-21/bin/java"));
    let s = launch_on(&jm(json!({"typeOptions": {"jdkPath": "C:\\jdk-21\\"}})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\jdk-21\\bin\\java.exe"));
}

#[test]
fn java_main_vm_args_before_classpath() {
    let s = launch(&jm(json!({"vmArgs": "-Xmx2g -XX:+UseG1GC"})));
    assert_eq!(s.args[..4], lits(&["-Xmx2g", "-XX:+UseG1GC", "-cp", "target/classes:lib/*"])[..]);
}

#[test]
fn java_main_injects_profiles() {
    let s = launch(&jm(json!({"typeOptions": {"profiles": "dev,local"}})));
    assert!(s.args.contains(&Word::lit("-Dspring.profiles.active=dev,local")));
}

#[test]
fn java_main_appends_program_args_after_main_class() {
    let s = launch(&jm(json!({"programArgs": "--server.port=8081"})));
    let i = s.args.iter().position(|a| *a == Word::lit("com.example.MyApp")).unwrap();
    assert_eq!(s.args[i..], lits(&["com.example.MyApp", "--server.port=8081"])[..]);
}

#[test]
fn java_main_without_classpath_omits_cp() {
    let s = launch(&jm(json!({"typeOptions": {"classpath": ""}})));
    assert!(!s.args.contains(&Word::lit("-cp")));
}

#[test]
fn java_main_runs_in_the_project_dir_even_with_a_build_root() {
    assert_eq!(launch(&jm(json!({"typeOptions": {"buildRoot": "/ws"}}))).cwd, Word::lit("/ws/api"));
}

#[test]
fn arguments_resolve_variables() {
    let s = launch(&jm(json!({"programArgs": "--config=${workspaceFolder}/conf --t ${env:TOKEN}", "typeOptions": {"classpath": "${env:CP}"}})));
    assert_eq!(s.args[1], Word(vec![Seg::Env("CP".into())]));
    assert_eq!(s.args[3], Word::lit("--config=/ws/conf"));
    assert_eq!(s.args[5], Word(vec![Seg::Env("TOKEN".into())]));
    let s = launch(&cfg(json!({"programArgs": "--a=${env:A}"})));
    assert_eq!(s.args[1], Word(vec![Seg::Lit("-Dspring-boot.run.arguments=--a=".into()), Seg::Env("A".into())]));
}

/// A classpath of thousands of entries is one argument of the launch script, never an IDE argument.
#[test]
fn large_classpath_stays_in_the_launch_script() {
    let cp: Vec<String> = (0..3000).map(|i| format!("/home/u/.m2/repository/org/lib{i}/1.0/lib{i}-1.0.jar")).collect();
    let cp = cp.join(":");
    let s = launch(&jm(json!({"typeOptions": {"classpath": cp}})));
    assert_eq!(s.args[1], Word::lit(&cp));
    let text = crate::launch::render_script(&s, "t", Platform::Mac);
    assert!(text.contains(&format!("'-cp' '{cp}'")));
}

// ---- prepareLaunch env ----

#[test]
fn gradle_vm_args_go_to_java_tool_options() {
    let mut o = gradle(json!({}));
    o["vmArgs"] = json!("-Dspring.config.name=foo -Duser.country=US");
    let s = launch(&cfg(o));
    assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), Some(Word::lit("-Dspring.config.name=foo -Duser.country=US")));
}

#[test]
fn gradle_vm_args_and_color_output_merge_into_one_java_tool_options() {
    let mut o = gradle(json!({"colorOutput": true}));
    o["vmArgs"] = json!("-Xmx2g");
    let s = launch(&cfg(o));
    let want = format!("-Dspring.output.ansi.enabled=ALWAYS -Dlogging.pattern.console={COLORED_LOG_PATTERN} -Xmx2g");
    assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), Some(Word::lit(&want)));
    assert_eq!(env_of(&s, "FORCE_COLOR"), Some(Word::lit("1")));
    assert_eq!(env_of(&s, "CLICOLOR_FORCE"), Some(Word::lit("1")));
    assert_eq!(env_of(&s, "SPRING_OUTPUT_ANSI_ENABLED"), Some(Word::lit("ALWAYS")));
}

#[test]
fn colored_pattern_uses_no_breaking_spaces_only() {
    assert!(!COLORED_LOG_PATTERN.contains(' '));
    assert_eq!(COLORED_LOG_PATTERN.matches('\u{a0}').count(), 6);
    assert!(COLORED_LOG_PATTERN.starts_with("%clr(%d{yyyy-MM-dd\\'T\\'HH:mm:ss.SSS}){faint}\u{a0}%clr(%5p)"));
    assert!(COLORED_LOG_PATTERN.contains("'\u{1b}[94m$1\u{1b}[0m'"));
}

#[test]
fn maven_and_java_main_vm_args_not_in_java_tool_options() {
    let s = launch(&cfg(json!({"vmArgs": "-Xmx2g"})));
    assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), None);
    let s = launch(&jm(json!({"vmArgs": "-Xmx2g"})));
    assert_eq!(env_of(&s, "JAVA_TOOL_OPTIONS"), None);
}

#[test]
fn gradle_blank_vm_args_do_not_set_java_tool_options() {
    let mut o = gradle(json!({}));
    o["vmArgs"] = json!("   ");
    assert_eq!(env_of(&launch(&cfg(o)), "JAVA_TOOL_OPTIONS"), None);
}

#[test]
fn jdk_path_flows_to_java_home_for_every_mode() {
    let s = launch(&cfg(gradle(json!({"jdkPath": "/usr/lib/jvm/zulu-21-amd64"}))));
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/usr/lib/jvm/zulu-21-amd64")));
    let s = launch(&cfg(json!({"typeOptions": {"jdkPath": "/usr/lib/jvm/zulu-21-amd64"}})));
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/usr/lib/jvm/zulu-21-amd64")));
    let s = launch(&jm(json!({"typeOptions": {"jdkPath": "/opt/jdk"}})));
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/opt/jdk")));
}

#[test]
fn empty_jdk_path_inherits_java_home_and_path() {
    let s = launch(&cfg(gradle(json!({"jdkPath": ""}))));
    assert_eq!(env_of(&s, "JAVA_HOME"), None);
    assert!(s.path_prepend.is_empty());
    assert!(s.env.iter().all(|(k, _)| k != "PATH"));
}

#[test]
fn jdk_path_sets_java_home_and_path() {
    for p in [Platform::Mac, Platform::Linux] {
        let s = launch_on(&cfg(gradle(json!({"jdkPath": "/usr/lib/jvm/zulu-21/"}))), p);
        assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("/usr/lib/jvm/zulu-21/")));
        assert_eq!(s.path_prepend, vec![Word::lit("/usr/lib/jvm/zulu-21/bin")]);
        assert!(s.env.iter().all(|(k, _)| k != "PATH"), "PATH never travels as an env var");
        let text = crate::launch::render_script(&s, "t", p);
        assert!(text.contains("export JAVA_HOME='/usr/lib/jvm/zulu-21/'\n"), "{text}");
        assert!(text.contains("export PATH='/usr/lib/jvm/zulu-21/bin':\"$PATH\"\n"), "{text}");
        assert!(text.contains("exec './gradlew' 'bootRun'\n"), "{text}");
    }
    let s = launch_on(&cfg(json!({"typeOptions": {"jdkPath": "C:\\Program Files\\Java\\jdk-21"}})), Platform::Windows);
    assert_eq!(env_of(&s, "JAVA_HOME"), Some(Word::lit("C:\\Program Files\\Java\\jdk-21")));
    assert_eq!(s.path_prepend, vec![Word::lit("C:\\Program Files\\Java\\jdk-21\\bin")]);
    let text = crate::launch::render_script(&s, "t", Platform::Windows);
    assert!(text.contains("$env:JAVA_HOME = 'C:\\Program Files\\Java\\jdk-21'"), "{text}");
    assert!(text.contains("$env:PATH = 'C:\\Program Files\\Java\\jdk-21\\bin' + ';' + $env:PATH"), "{text}");
    assert!(text.contains("& 'mvn.cmd' 'spring-boot:run'"), "{text}");
    // `~` is the user's home, `${...}` stays an environment reference.
    let s = launch(&cfg(json!({"typeOptions": {"jdkPath": "~/.sdkman/candidates/java/21"}})));
    assert_eq!(s.path_prepend[0].render(Platform::Mac), "\"${HOME}\"'/.sdkman/candidates/java/21/bin'");
}

// ---- watch_launch (startRebuildWatcher / shouldStartWatcher) ----

#[test]
fn watch_spec_for_gradle_rebuild_on_save() {
    let c = cfg(gradle(json!({"rebuildOnSave": true, "buildRoot": "/ws", "jdkPath": "/opt/jdk-21"})));
    let w = SpringBoot.watch_launch(&c, &ctx_for(Platform::Mac)).expect("watcher");
    assert_eq!(w.cwd, Word::lit("/ws"));
    assert_eq!(w.program, Word::lit("./gradlew"));
    assert_eq!(w.args, lits(&["-t", "--console=plain", ":backend:classes", ":backend:processResources"]));
    assert_eq!(env_of(&w, "JAVA_HOME"), Some(Word::lit("/opt/jdk-21")));
    assert_eq!(w.path_prepend, vec![Word::lit("/opt/jdk-21/bin")]);
    // Without a build root: the project directory, unscoped tasks.
    let w = SpringBoot.watch_launch(&cfg(gradle(json!({"rebuildOnSave": true}))), &ctx_for(Platform::Mac)).unwrap();
    assert_eq!((w.cwd, w.args), (Word::lit("/ws/backend"), lits(&["-t", "--console=plain", "classes", "processResources"])));
    assert!(w.env.is_empty());
    // System Gradle, Windows wrapper.
    let w = SpringBoot.watch_launch(&cfg(gradle(json!({"rebuildOnSave": true, "gradleCommand": "gradle", "gradlePath": "/opt/g"}))), &ctx_for(Platform::Mac)).unwrap();
    assert_eq!(w.program, Word::lit("/opt/g/bin/gradle"));
    let w = SpringBoot.watch_launch(&cfg(gradle(json!({"rebuildOnSave": true, "buildRoot": "C:\\ws"}))), &ctx_for(Platform::Windows)).unwrap();
    assert_eq!((w.program, w.cwd), (Word::lit(".\\gradlew.bat"), Word::lit("C:\\ws")));
    assert_eq!(w.args[2], Word::lit(":backend:classes"));
}

#[test]
fn watch_only_for_gradle_and_java_main_with_rebuild_on_save() {
    let ctx = ctx_for(Platform::Mac);
    assert!(SpringBoot.watch_launch(&cfg(gradle(json!({}))), &ctx).is_none());
    assert!(SpringBoot.watch_launch(&cfg(json!({"typeOptions": {"rebuildOnSave": true}})), &ctx).is_none(), "maven has no watch");
    assert!(SpringBoot.watch_launch(&jm(json!({"typeOptions": {"rebuildOnSave": true}})), &ctx).is_some());
}

// ---- validate (SpringBootTypeOptionsSchema.superRefine) ----

#[test]
fn validate_java_main_needs_main_class_and_classpath() {
    assert!(SpringBoot.validate(&jm(json!({}))).is_empty());
    assert_eq!(
        SpringBoot.validate(&jm(json!({"typeOptions": {"mainClass": " ", "classpath": ""}}))),
        vec![
            FieldError { field_key: "typeOptions.mainClass".into(), message: "mainClass is required for java-main launch".into() },
            FieldError { field_key: "typeOptions.classpath".into(), message: "classpath is required for java-main launch".into() },
        ]
    );
    assert!(SpringBoot.validate(&cfg(json!({}))).is_empty(), "maven needs neither");
}

#[test]
fn validate_rejects_unknown_modes() {
    let e = SpringBoot.validate(&cfg(json!({"typeOptions": {"launchMode": "ant"}})));
    assert_eq!(e[0].field_key, "typeOptions.launchMode");
    let e = SpringBoot.validate(&cfg(gradle(json!({"gradleCommand": "gradlew"}))));
    assert_eq!(e[0].field_key, "typeOptions.gradleCommand");
    assert!(SpringBoot.launch(&cfg(json!({"typeOptions": {"launchMode": "ant"}})), &ctx_for(Platform::Mac)).is_err());
}

// ---- legacy shapes (migrateSpringBoot.test.ts) ----

fn raw(to: Value) -> RunConfig {
    RunConfig::from_value(json!({"id": "i", "name": "n", "type": "spring-boot", "typeOptions": to})).unwrap()
}

#[test]
fn legacy_launch_mode_defaults_to_build_tool() {
    let o = opts(&raw(json!({"buildTool": "gradle", "profiles": "dev"})));
    assert_eq!((o.launch_mode.as_str(), o.build_tool.as_str(), o.profiles.as_str()), ("gradle", "gradle", "dev"));
    // It launches as such.
    assert_eq!(SpringBoot.launch(&raw(json!({"buildTool": "gradle"})), &ctx_for(Platform::Mac)).unwrap().args, lits(&["bootRun"]));
}

#[test]
fn legacy_new_fields_read_as_empty() {
    let o = opts(&raw(json!({"buildTool": "maven"})));
    assert_eq!(o.main_class, "");
    assert_eq!(o.classpath, "");
    assert_eq!(o.jdk_path, "");
    assert_eq!(o.module, "");
    assert_eq!(o.gradle_command, "./gradlew");
}

#[test]
fn legacy_reading_preserves_set_values() {
    let o = opts(&raw(json!({"launchMode": "java-main", "buildTool": "maven", "gradleCommand": "gradle", "profiles": "",
                             "mainClass": "com.example.App", "classpath": "target/classes", "jdkPath": "/opt/jdk-21", "module": ""})));
    assert_eq!((o.launch_mode.as_str(), o.main_class.as_str(), o.jdk_path.as_str()), ("java-main", "com.example.App", "/opt/jdk-21"));
    assert_eq!(o.gradle_command, "gradle");
}

#[test]
fn legacy_empty_type_options() {
    let o = opts(&raw(json!({})));
    assert_eq!((o.launch_mode.as_str(), o.build_tool.as_str()), ("maven", "maven"));
    let o = opts(&raw(json!({"launchMode": "gradle"})));
    assert_eq!(o.build_tool, "gradle", "buildTool follows a gradle launchMode");
}

// ---- real shell ----

/// Runs the rendered script with /bin/sh against a fake Maven install and JDK.
#[test]
fn script_really_runs_maven_from_the_build_root_with_the_jdk() {
    let _host = MockHost::install();
    let dir = std::env::temp_dir().join(format!("rcm-sb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["maven/bin", "jdk/bin", "ws/backend"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let fake = |path: &std::path::Path, body: &str| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    fake(&dir.join("maven/bin/mvn"), "#!/bin/sh\nfor a in \"$@\"; do echo \"arg=$a\"; done\necho \"pwd=$(basename \"$PWD\") home=$(basename \"$JAVA_HOME\") java=$(command -v java)\"\n");
    fake(&dir.join("jdk/bin/java"), "#!/bin/sh\n");
    let d = |s: &str| dir.join(s).to_string_lossy().into_owned();
    let c = cfg(json!({"programArgs": "--a=1 \"--b=x y\"", "vmArgs": "-Xmx1g", "typeOptions": {"mavenPath": d("maven"), "jdkPath": d("jdk"), "buildRoot": d("ws")}}));
    let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: d("ws"), workspace_folder_name: "ws".into(), platform: Platform::Mac };
    let spec = SpringBoot.launch(&c, &ctx).unwrap();
    let script = dir.join("run.sh");
    std::fs::write(&script, crate::launch::render_script(&spec, "t", Platform::Mac)).unwrap();
    let out = std::process::Command::new("/bin/sh").arg(&script).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(
        text.lines().collect::<Vec<_>>()[..3],
        ["arg=spring-boot:run", "arg=-Dspring-boot.run.arguments=--a=1 --b=x y", "arg=-Dspring-boot.run.jvmArguments=-Xmx1g"]
    );
    assert!(text.contains(&format!("pwd=ws home=jdk java={}", d("jdk/bin/java"))), "{text}");
}

// ---- recomputeClasspathOnRun (prepare) ----

type Seen = Rc<RefCell<Vec<String>>>;

fn shell_host(answer: impl Fn(&str) -> ProcessOutput + 'static) -> (MockHost, Seen) {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    let seen: Seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process("sh", move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script.clone());
        Ok(answer(&script))
    });
    (host, seen)
}

fn out(status: i32, stdout: &str, stderr: &str) -> ProcessOutput {
    ProcessOutput { status: Some(status), stdout: stdout.into(), stderr: stderr.into() }
}

fn recompute_cfg(to: Value) -> RunConfig {
    let mut t = json!({"recomputeClasspathOnRun": true, "classpath": "stale"});
    for (k, v) in to.as_object().unwrap() {
        t[k] = v.clone();
    }
    jm(json!({"projectPath": "backend", "typeOptions": t}))
}

#[test]
fn prepare_recomputes_the_maven_classpath_before_a_java_main_run() {
    let (host, seen) = shell_host(|_| out(0, "/m2/a.jar:/m2/b.jar\n", ""));
    host.add_file("backend/pom.xml", "<project/>");
    let project = host.invocation().project().unwrap();
    let c = recompute_cfg(json!({"jdkPath": "/opt/jdk"}));
    let fresh = SpringBoot.prepare(&project, &c, &ctx_for(Platform::Mac)).unwrap().expect("a fresh configuration");
    assert_eq!(fresh.opt_str("classpath"), "/ws/backend/target/classes:/m2/a.jar:/m2/b.jar");
    assert_eq!(fresh.id(), c.id());
    let script = seen.borrow().last().unwrap().clone();
    assert!(script.contains("cd '/ws/backend' || exit 1"), "{script}");
    assert!(script.contains("export JAVA_HOME='/opt/jdk'"), "{script}");
    assert!(script.contains("exec 'mvn' '-q' 'dependency:build-classpath' '-DincludeScope=runtime' '-Dmdep.outputFile=/dev/stdout'"), "{script}");
    assert!(host.tasks().iter().any(|t| t.title.contains("classpath")), "runs inside a task");
}

#[test]
fn prepare_recomputes_the_gradle_classpath_of_the_module() {
    let (host, seen) = shell_host(|_| out(0, "> Task :x\nRCM_CP_BEGIN\n/ws/backend/build/classes/java/main:/g/x.jar\nRCM_CP_END\n", ""));
    host.add_file("build.gradle", "");
    host.add_file("backend/build.gradle", "");
    let project = host.invocation().project().unwrap();
    let c = recompute_cfg(json!({"buildTool": "gradle", "buildRoot": "/ws"}));
    let fresh = SpringBoot.prepare(&project, &c, &ctx_for(Platform::Mac)).unwrap().unwrap();
    assert_eq!(fresh.opt_str("classpath"), "/ws/backend/build/classes/java/main:/g/x.jar");
    let script = seen.borrow().last().unwrap().clone();
    assert!(script.contains("cd '/ws' || exit 1"), "{script}");
    assert!(script.contains("RCM_CP_BEGIN") && script.contains("__printRuntimeClasspath"), "init script is written: {script}");
    let init = format!("_cpinit.gradle' '{}'", ":backend:__printRuntimeClasspath");
    assert!(script.contains("exec './gradlew' '-q' '--console=plain' '--init-script' '") && script.contains(&init), "{script}");
    assert!(script.contains("-rcm-x_cpinit.gradle"), "helper file named after the ide id: {script}");
}

#[test]
fn prepare_uses_the_build_tool_the_build_root_really_has() {
    let (host, seen) = shell_host(|_| out(0, "RCM_CP_BEGIN\n/cp\nRCM_CP_END", ""));
    host.add_file("backend/build.gradle.kts", "");
    let project = host.invocation().project().unwrap();
    let fresh = SpringBoot.prepare(&project, &recompute_cfg(json!({"buildTool": "maven"})), &ctx_for(Platform::Mac)).unwrap().unwrap();
    assert_eq!(fresh.opt_str("classpath"), "/cp");
    assert!(seen.borrow().last().unwrap().contains("'__printRuntimeClasspath'"));
}

#[test]
fn prepare_reports_a_failing_build() {
    let (host, _) = shell_host(|_| out(1, "", "BUILD FAILURE\n"));
    host.add_file("backend/pom.xml", "<project/>");
    let project = host.invocation().project().unwrap();
    let e = SpringBoot.prepare(&project, &recompute_cfg(json!({})), &ctx_for(Platform::Mac)).unwrap_err();
    assert!(e.contains("exited 1") && e.contains("BUILD FAILURE"), "{e}");
}

#[test]
fn prepare_does_nothing_without_the_toggle_or_outside_java_main() {
    let (host, seen) = shell_host(|_| out(0, "", ""));
    let project = host.invocation().project().unwrap();
    let ctx = ctx_for(Platform::Mac);
    assert_eq!(SpringBoot.prepare(&project, &jm(json!({})), &ctx).unwrap(), None);
    assert_eq!(SpringBoot.prepare(&project, &cfg(json!({"typeOptions": {"recomputeClasspathOnRun": true}})), &ctx).unwrap(), None);
    assert!(seen.borrow().is_empty());
}

#[test]
fn windows_maven_classpath_goes_through_a_file() {
    let host = MockHost::install().with_capabilities(&["project.read", "process:powershell"]);
    host.set_project_root(Some("C:\\ws"));
    platform::set_for_test(Platform::Windows);
    let seen: Seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process("powershell", move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script);
        Ok(out(0, "", ""))
    });
    let project = host.invocation().project().unwrap();
    let c = recompute_cfg(json!({}));
    // The output file is not there in the mock: the error names it.
    let e = SpringBoot.prepare(&project, &c, &ctx_for(Platform::Windows)).unwrap_err();
    let script = seen.borrow().last().unwrap().clone();
    assert!(!script.starts_with('\u{feff}'), "no BOM in a -Command script");
    assert!(script.contains("Set-Location -LiteralPath 'C:\\ws\\backend'"), "{script}");
    assert!(script.contains("& 'mvn.cmd' '-q' 'dependency:build-classpath' '-DincludeScope=runtime' '-Dmdep.outputFile="), "{script}");
    assert!(script.contains("-rcm-x_cp.txt'"), "{script}");
    assert!(e.contains("_cp.txt"), "{e}");
}

// ---- recompute budget (fix round: host::start polled, own 90 s cap) ----

#[test]
fn timeout_message_matches_the_ts_recompute_timeout_error() {
    let m = classpath::timeout_message("./gradlew", 90_000, "");
    assert!(m.contains("./gradlew") && m.contains("90s") && m.to_lowercase().contains("again"), "{m}");
    assert!(!m.contains("Last output"));
    assert!(!classpath::timeout_message("mvn", 90_000, "   \n").contains("Last output"));
    let long = format!("{}RELEVANT TAIL LINE", "early junk\n".repeat(200));
    let m = classpath::timeout_message("./gradlew", 90_000, &long);
    assert!(m.contains("Last output:\n") && m.contains("RELEVANT TAIL LINE"), "{m}");
    assert!(m.len() < long.len() + 500);
}

#[test]
fn prepare_kills_a_hanging_build_at_90s_renewing_the_task_budget() {
    let (host, _) = shell_host(|_| out(0, "", ""));
    host.add_file("backend/pom.xml", "<project/>");
    let project = host.invocation().project().unwrap();
    crate::runs::state::set_now_for_test(1_000_000);
    let killed = crate::proc::test::hanging(1_000, "Downloading...\n");
    let e = SpringBoot.prepare(&project, &recompute_cfg(json!({})), &ctx_for(Platform::Mac)).unwrap_err();
    assert!(killed.get(), "the build tool is killed");
    assert!(e.contains("did not finish within 90s") && e.contains("Downloading...") && e.contains("saved classpath is used"), "{e}");
    let task = host.tasks().into_iter().find(|t| t.title.contains("classpath")).unwrap();
    assert!(task.reports.len() >= 89 && task.ended, "each poll renews the budget: {}", task.reports.len());
    assert!(host.process_runs().is_empty(), "no blocking run_command");
}

#[test]
fn recompute_action_timeout_posts_the_ts_guidance() {
    let (host, mut s) = session_host();
    let killed = crate::proc::test::hanging(1_000, "Starting a Gradle Daemon\n");
    let c = recompute_cfg(json!({})).to_value();
    let r = act("recomputeClasspath", json!({"config": c}), &mut s).unwrap();
    assert!(killed.get());
    assert_eq!(r[0]["cmd"], "error");
    let m = r[0]["message"].as_str().unwrap();
    assert!(m.starts_with("Classpath recompute timed out — click Recompute again."), "{m}");
    let n = host.notifications();
    assert!(n.iter().any(|n| n.level == openidea_plugin::NotificationLevel::Warning && n.body.contains("click \"Recompute classpath\" again")), "{n:?}");
    assert!(host.logs().iter().any(|(_, l)| l.contains("Starting a Gradle Daemon")), "stderr tail logged");
}

// ---- editor actions ----

fn session_host() -> (MockHost, EditorSession) {
    let (host, _) = shell_host(|_| out(0, "/m2/a.jar\n", ""));
    host.add_file("backend/pom.xml", "<project/>");
    host.add_file("backend/src/main/resources/application-dev.properties", "server.port=8181\n");
    host.add_file("backend/src/main/resources/application.properties", "server.port=8080\n");
    let s = EditorSession::new(crate::editor::Mode::Create, "spring-boot", "/ws", "backend");
    (host, s)
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Option<Vec<Value>> {
    SpringBoot.editor_actions().unwrap().on_message(cmd, &msg, s)
}

#[test]
fn recompute_classpath_action_replies_the_classpath() {
    let (_h, mut s) = session_host();
    let c = recompute_cfg(json!({"recomputeClasspathOnRun": false})).to_value();
    let r = act("recomputeClasspath", json!({"cmd": "recomputeClasspath", "config": c}), &mut s).unwrap();
    assert_eq!(r, vec![json!({"cmd": "classpathComputed", "classpath": "/ws/backend/target/classes:/m2/a.jar"})]);
}

#[test]
fn recompute_classpath_action_reports_failures() {
    let (host, _) = shell_host(|_| out(1, "", "no mvn"));
    host.add_file("backend/pom.xml", "<project/>");
    let mut s = EditorSession::new(crate::editor::Mode::Create, "spring-boot", "/ws", "backend");
    let c = recompute_cfg(json!({})).to_value();
    let r = act("recomputeClasspath", json!({"config": c}), &mut s).unwrap();
    assert_eq!(r[0]["cmd"], "error");
    assert!(r[0]["message"].as_str().unwrap().starts_with("Classpath recompute failed: "), "{r:?}");
}

#[test]
fn detect_port_action_follows_the_profile() {
    let (_h, mut s) = session_host();
    let c = cfg(json!({"typeOptions": {"profiles": "dev"}})).to_value();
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
    let r = act("validateProjectPath", json!({"fieldKey": "projectPath", "projectPath": "backend/src", "buildTool": "maven"}), &mut s).unwrap();
    assert_eq!(r, vec![json!({"cmd": "projectPathValidated", "fieldKey": "projectPath", "ok": false, "reason": "No Maven (pom.xml) project found here.", "suggestion": "backend"})]);
}

#[test]
fn other_messages_are_not_handled() {
    let (_h, mut s) = session_host();
    assert_eq!(act("loadTasks", json!({}), &mut s), None);
}

#[test]
fn registered_for_spring_boot() {
    let a = crate::adapters::adapter("spring-boot").unwrap();
    assert_eq!((a.kind(), a.label()), ("spring-boot", "Spring Boot"));
    assert!(a.needs_folder_pick());
    assert!(a.editor_actions().is_some());
}

// ---- debug (`prepareLaunch({ debug: true })`) ----

fn debug_on(c: &RunConfig) -> LaunchSpec {
    let _h = MockHost::install();
    SpringBoot.debug_launch(c, &ctx_for(Platform::Mac)).expect("a debug branch").unwrap()
}

#[test]
fn debug_maven_puts_the_agent_into_jvm_arguments_after_the_vm_args() {
    let c = cfg(json!({"vmArgs": "-Xmx1g", "typeOptions": {"debugPort": 8787}}));
    let s = debug_on(&c);
    let jvm = s.args.iter().find_map(|w| literal(w).and_then(|t| t.strip_prefix("-Dspring-boot.run.jvmArguments=").map(str::to_string)));
    assert_eq!(jvm.as_deref(), Some("-Xmx1g -agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:8787"));
    assert!(env_of(&s, "MAVEN_OPTS").is_none() && env_of(&s, "JAVA_TOOL_OPTIONS").is_none(), "never on the Maven JVM");
    let plain = launch(&cfg(json!({})));
    assert!(!plain.args.iter().any(|w| literal(w).is_some_and(|t| t.contains("jdwp"))), "a plain run has no agent");
}

#[test]
fn debug_gradle_writes_a_boot_run_init_script() {
    let s = debug_on(&cfg(gradle(json!({}))));
    let (path, text) = s.files.first().expect("the init script");
    assert!(path.ends_with(&format!("-rcm-x.debug.gradle")), "{path}");
    assert!(text.contains("it.name == 'bootRun'") && text.contains("suspend=n,address=127.0.0.1:5005"), "{text}");
    assert_eq!(&s.args[..3], &[Word::lit("--init-script"), Word::lit(path), Word::lit("bootRun")]);
}

#[test]
fn debug_java_main_puts_the_agent_first() {
    let s = debug_on(&jm(json!({"vmArgs": "-Xmx1g"})));
    assert_eq!(literal(&s.args[0]).unwrap(), "-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:5005");
    assert_eq!(literal(&s.args[1]).unwrap(), "-Xmx1g");
    assert_eq!(SpringBoot.debugger(&jm(json!({}))), Some(DebugKind::Jvm { port: 5005 }));
}
