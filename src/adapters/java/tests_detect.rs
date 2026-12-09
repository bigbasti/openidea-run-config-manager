//! Ports of `test/JavaAdapter.detect.test.ts` (detect and detectStreaming), the streaming patches of
//! the slow probes and the golden context. TS `/proj` is the project folder `proj` of a project rooted
//! at `/ws`.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{ProcessOutput, SdkInfo};
use serde_json::{json, Value};

use super::*;
use crate::util::platform::{self, Platform};

fn host_with(files: &[(&str, &str)]) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    for (p, t) in files {
        host.add_file(p, t);
        // The mock reports a directory only when it was added.
        let mut dir = *p;
        while let Some((parent, _)) = dir.rsplit_once('/') {
            host.add_dir(parent);
            dir = parent;
        }
    }
    host
}

fn detect(host: &MockHost, folder: &str) -> Detection {
    Java.detect(&host.invocation().project().unwrap(), folder)
}

fn run_slow(h: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    Java.detect_slow(&h.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

fn sdk(kind: &str, path: &str, home: Option<&str>, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo { kind: kind.into(), name: kind.into(), path: path.into(), version: version.map(Into::into), source: "idea".into(), home: home.map(Into::into), active }
}

/// A shell that answers scripts by exact text (`""` and exit 1 for anything else).
fn scripted(host: &MockHost, answers: &[(&str, &str)]) -> Rc<RefCell<Vec<String>>> {
    let answers: Vec<(String, String)> = answers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process("sh", move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script.clone());
        Ok(match answers.iter().find(|(k, _)| *k == script) {
            Some((_, v)) => ProcessOutput { status: Some(0), stdout: v.clone(), stderr: String::new() },
            None => ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() },
        })
    });
    seen
}

const APP: &str = "package com.example;\npublic class App { public static void main(String[] args) {} }";
const MAIN: (&str, &str) = ("proj/src/main/java/com/example/App.java", APP);

fn not_detected(d: &Detection) -> bool {
    d.context == json!({}) && d.pending.is_empty()
}

// ---- detect ----

#[test]
fn returns_nothing_for_an_empty_folder() {
    let d = detect(&host_with(&[]), "proj");
    assert!(not_detected(&d));
    assert_eq!(d.defaults["type"], "java");
}

#[test]
fn framework_projects_belong_to_their_own_adapter() {
    for pom in [
        "<project><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></project>",
        "<project><dependency><groupId>io.quarkus</groupId></dependency></project>",
        "<project><dependency><artifactId>tomcat-embed-core</artifactId></dependency></project>",
    ] {
        let d = detect(&host_with(&[("proj/pom.xml", pom), MAIN]), "proj");
        assert_eq!(d.context, json!({}), "{pom}");
        assert!(d.defaults["typeOptions"]["mainClass"].is_null(), "no detected values: {pom}");
    }
    for gradle in ["plugins { id 'org.springframework.boot' }", "plugins { id 'io.quarkus' }", "dependencies { implementation 'org.apache.tomcat:tomcat-embed-core' }"] {
        assert_eq!(detect(&host_with(&[("proj/build.gradle", gradle), MAIN]), "proj").context, json!({}), "{gradle}");
    }
}

#[test]
fn framework_project_is_left_to_the_streaming_probe_of_the_manual_pick() {
    let d = detect(&host_with(&[("proj/pom.xml", "<artifactId>spring-boot-starter-web</artifactId>"), MAIN]), "proj");
    assert_eq!(
        d.pending,
        ["typeOptions.gradleCommand", "typeOptions.buildRoot", "typeOptions.mainClass", "typeOptions.classpath", "typeOptions.jdkPath", "typeOptions.gradlePath", "typeOptions.mavenPath"]
    );
    assert_eq!(d.defaults["typeOptions"]["customArgs"], "");
    assert_eq!(d.defaults["typeOptions"]["debugPort"], 5005);
}

#[test]
fn detects_a_plain_maven_project() {
    let d = detect(&host_with(&[("proj/pom.xml", "<project><groupId>com.example</groupId></project>"), MAIN]), "proj");
    assert_eq!(d.defaults["type"], "java");
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["launchMode"].as_str(), to["buildTool"].as_str(), to["mainClass"].as_str()), (Some("maven"), Some("maven"), Some("com.example.App")));
    assert_eq!(to["classpath"], "target/classes:target/dependency/*");
    assert_eq!(to["buildRoot"], "");
    assert_eq!(d.context["buildTool"], "maven");
    assert_eq!(d.context["hasApplicationPlugin"], false);
    assert_eq!(d.context["buildRoot"], "/ws/proj");
    assert_eq!(d.pending, ["typeOptions.jdkPath", "typeOptions.gradlePath", "typeOptions.mavenPath"]);
}

#[test]
fn detects_a_plain_gradle_project_with_the_application_plugin() {
    let d = detect(
        &host_with(&[("proj/build.gradle", "plugins { id \"application\" }\napplication { mainClass = \"com.example.App\" }"), MAIN]),
        "proj",
    );
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["launchMode"].as_str(), to["buildTool"].as_str(), to["gradleCommand"].as_str()), (Some("gradle"), Some("gradle"), Some("gradle")));
    assert_eq!(to["classpath"], "build/classes/java/main:build/libs/*");
    assert_eq!(d.context["hasApplicationPlugin"], true);
    let d = detect(&host_with(&[("proj/build.gradle.kts", "plugins { application }"), MAIN]), "proj");
    assert_eq!(d.context["hasApplicationPlugin"], true);
    let d = detect(&host_with(&[("proj/build.gradle", "plugins { id 'java' }"), MAIN]), "proj");
    assert_eq!(d.context["hasApplicationPlugin"], false);
}

#[test]
fn a_bare_source_tree_defaults_to_java_main() {
    let d = detect(&host_with(&[MAIN]), "proj");
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["launchMode"].as_str(), to["buildTool"].as_str(), to["classpath"].as_str()), (Some("java-main"), Some("maven"), Some("")));
    assert_eq!(d.context["buildTool"], Value::Null);
    assert!(d.context.get("classpath").is_none());
    assert_eq!(d.context["buildRoot"], "/ws/proj");
    let d = detect(&host_with(&[("proj/src/main/kotlin/App.kt", "fun main() {}")]), "proj");
    assert_eq!(d.defaults["typeOptions"]["launchMode"], "java-main");
}

#[test]
fn defaults_include_debug_port_and_color_output() {
    let d = detect(&host_with(&[("proj/pom.xml", "<project><groupId>com.example</groupId></project>"), MAIN]), "proj");
    assert_eq!((d.defaults["typeOptions"]["debugPort"].clone(), d.defaults["typeOptions"]["colorOutput"].clone()), (json!(5005), json!(true)));
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["customArgs"].as_str(), to["module"].as_str(), to["jdkPath"].as_str(), to["gradlePath"].as_str(), to["mavenPath"].as_str()), (Some(""), Some(""), Some(""), Some(""), Some("")));
}

#[test]
fn classpath_hint_uses_the_platform_separator() {
    let h = host_with(&[("proj/pom.xml", "<project/>"), MAIN]);
    platform::set_for_test(Platform::Windows);
    assert_eq!(detect(&h, "proj").defaults["typeOptions"]["classpath"], "target/classes;target/dependency/*");
}

#[test]
fn the_wrapper_of_the_gradle_root_wins() {
    let h = host_with(&[("settings.gradle", ""), ("gradlew", "#!/bin/sh"), ("proj/build.gradle", "plugins { id 'java' }"), MAIN]);
    let d = detect(&h, "proj");
    assert_eq!(d.defaults["typeOptions"]["gradleCommand"], "./gradlew");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "/ws");
    assert_eq!(d.context["gradleCommand"], "./gradlew");
}

#[test]
fn a_maven_module_runs_from_the_reactor() {
    let h = host_with(&[("pom.xml", "<project><modules><module>proj</module></modules></project>"), ("proj/pom.xml", "<project/>"), MAIN]);
    let d = detect(&h, "proj");
    assert_eq!((d.context["buildRoot"].as_str(), d.defaults["typeOptions"]["buildRoot"].as_str()), (Some("/ws"), Some("/ws")));
}

// ---- detectStreaming ----

#[test]
fn emits_on_a_spring_boot_project_too_manual_pick() {
    let h = host_with(&[("proj/pom.xml", "<project><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></project>"), MAIN]);
    scripted(&h, &[]);
    let p = run_slow(&h, "proj");
    assert_eq!(p[0].context_patch, json!({"buildTool": "maven", "hasApplicationPlugin": false}));
    assert_eq!(p[0].defaults_patch, Some(json!({"type": "java", "typeOptions": {"buildTool": "maven", "launchMode": "maven"}})));
    assert!(p[0].resolved.is_empty());
    let resolved: Vec<String> = p.iter().flat_map(|x| x.resolved.clone()).collect();
    for k in ["gradleCommand", "buildRoot", "mainClass", "classpath", "jdkPath", "gradlePath", "mavenPath"] {
        assert!(resolved.contains(&format!("typeOptions.{k}")), "{k} resolved: {resolved:?}");
    }
    assert_eq!(p[1].context_patch, json!({"gradleCommand": "gradle", "buildRoot": "/ws/proj"}));
    assert_eq!(p[1].defaults_patch, Some(json!({"typeOptions": {"gradleCommand": "gradle", "buildRoot": ""}})));
    assert_eq!(p[2].context_patch["mainClasses"][0]["fqn"], "com.example.App");
    assert_eq!(p[2].defaults_patch, Some(json!({"typeOptions": {"mainClass": "com.example.App"}})));
    assert_eq!(p[3].context_patch, json!({"classpath": "target/classes:target/dependency/*"}));
    assert_eq!(p[3].defaults_patch, Some(json!({"typeOptions": {"classpath": "target/classes:target/dependency/*"}})));
}

#[test]
fn a_manual_pick_of_a_gradle_framework_project_streams_gradle() {
    let h = host_with(&[("gradlew", "#!/bin/sh"), ("settings.gradle", ""), ("proj/build.gradle.kts", "plugins { id(\"org.springframework.boot\") }\napplication {}"), MAIN]);
    scripted(&h, &[]);
    let p = run_slow(&h, "proj");
    assert_eq!(p[0].context_patch, json!({"buildTool": "gradle", "hasApplicationPlugin": true}));
    assert_eq!(p[0].defaults_patch, Some(json!({"type": "java", "typeOptions": {"buildTool": "gradle", "launchMode": "gradle"}})));
    assert_eq!(p[1].context_patch, json!({"gradleCommand": "./gradlew", "buildRoot": "/ws"}));
    assert_eq!(p[1].defaults_patch, Some(json!({"typeOptions": {"gradleCommand": "./gradlew", "buildRoot": "/ws"}})));
    assert_eq!(p[3].context_patch, json!({"classpath": "build/classes/java/main:build/libs/*"}));
}

#[test]
fn emits_nothing_when_the_folder_is_neither_a_build_project_nor_a_source_tree() {
    let h = host_with(&[]);
    scripted(&h, &[]);
    assert!(run_slow(&h, "empty").is_empty());
}

#[test]
fn an_auto_detected_project_streams_only_the_installs() {
    let h = host_with(&[("proj/pom.xml", "<project/>"), MAIN]);
    scripted(&h, &[]);
    let p = run_slow(&h, "proj");
    assert_eq!(p.len(), 3);
    assert_eq!(p[0].context_patch, json!({"jdks": []}));
    assert_eq!(p[1].resolved, ["typeOptions.jdkPath"]);
    assert_eq!(p[2].resolved, ["typeOptions.gradlePath", "typeOptions.mavenPath"]);
}

// ---- fixture + golden ----

fn fixture_host() -> MockHost {
    let h = host_with(&[]);
    macro_rules! fx {
        ($($p:literal),*) => {
            $( h.add_file(concat!("demo/", $p), include_str!(concat!("../../../tests/fixtures/java/demo/", $p))); )*
        };
    }
    fx!(
        "settings.gradle",
        "gradlew",
        "build.gradle",
        "tools/build.gradle",
        "tools/src/main/java/com/example/tools/App.java",
        "tools/src/main/java/com/example/tools/internal/Importer.java"
    );
    h.set_sdks(vec![
        sdk("jdk", "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home", None, Some("21.0.2"), true),
        sdk("jdk", "/Users/u/.sdkman/candidates/java/17.0.9-zulu", None, None, false),
        sdk("maven", "/opt/homebrew/opt/maven/libexec", None, Some("3.9.6"), false),
    ]);
    let d = "/Users/u/.gradle/wrapper/dists";
    scripted(
        &h,
        &[
            ("env", "HOME=/Users/u\n"),
            (&format!("ls -1A -- '{d}' 2>/dev/null"), "gradle-8.5-bin\n"),
            (&format!("ls -1A -- '{d}/gradle-8.5-bin' 2>/dev/null"), "abc\n"),
            (&format!("ls -1A -- '{d}/gradle-8.5-bin/abc' 2>/dev/null"), "gradle-8.5\n"),
            ("cat -- '/Users/u/.sdkman/candidates/java/17.0.9-zulu/release'", "JAVA_VERSION=\"17.0.9\"\nIMPLEMENTOR=\"Azul Systems, Inc.\"\n"),
        ],
    );
    h
}

#[test]
fn fixture_detection_of_a_gradle_application_module() {
    let h = fixture_host();
    let d = detect(&h, "demo/tools");
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["launchMode"].as_str(), to["gradleCommand"].as_str(), to["buildRoot"].as_str()), (Some("gradle"), Some("./gradlew"), Some("/ws/demo")));
    assert_eq!(to["mainClass"], "com.example.tools.App");
    assert_eq!(d.context["hasApplicationPlugin"], true);
    let mains: Vec<&str> = d.context["mainClasses"].as_array().unwrap().iter().map(|m| m["fqn"].as_str().unwrap()).collect();
    assert_eq!(mains, ["com.example.tools.App", "com.example.tools.internal.Importer"]);
}

#[test]
fn slow_detection_streams_jdks_then_versions_then_build_tools() {
    let h = fixture_host();
    let p = run_slow(&h, "demo/tools");
    assert_eq!(p.len(), 3);
    assert_eq!(p[0].defaults_patch, Some(json!({"typeOptions": {"jdkPath": "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"}})));
    assert_eq!(p[1].context_patch["jdks"][1], json!({"path": "/Users/u/.sdkman/candidates/java/17.0.9-zulu", "version": "17.0.9", "vendor": "Azul Systems, Inc."}));
    assert_eq!(p[2].context_patch["mavenInstalls"], json!(["/opt/homebrew/opt/maven/libexec"]));
}

/// The editor's context after detection and every streaming patch.
#[test]
fn java_context_golden() {
    let h = fixture_host();
    let mut ctx = detect(&h, "demo/tools").context;
    for p in run_slow(&h, "demo/tools") {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let keys: Vec<&str> = ctx.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["buildTool", "gradleCommand", "hasApplicationPlugin", "mainClasses", "jdks", "gradleInstalls", "mavenInstalls", "buildRoot", "classpath"]);
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/java.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}
