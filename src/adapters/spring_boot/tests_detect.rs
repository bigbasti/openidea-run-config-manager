//! Detection: ports of `test/SpringBootAdapter.test.ts` (detect), `findSpringProfiles.test.ts`,
//! `findMainClasses.test.ts`, `readServerPort.test.ts`, `detectDevTools.test.ts`,
//! `detectCustomLogback.test.ts`, `validateBuildProjectPath.test.ts`, plus build roots, installed
//! tools, the streaming patches and the golden context. TS `/proj` is the project folder `proj`
//! of a project rooted at `/ws`.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{ProcessOutput, SdkInfo};
use serde_json::{json, Value};

use super::build_path::{validate_build_project_path, BuildPath};
use super::build_tools::detect_build_tools;
use super::detect::*;
use super::jdks::{detect_jdks, parse_java_version, parse_release, probe_versions, JdkInfo};
use super::main_classes::find_main_classes;
use super::profiles::find_spring_profiles;
use super::*;
use crate::util::platform::{self, Platform};

fn host_with(files: &[(&str, &str)]) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    for (p, t) in files {
        host.add_file(p, t);
    }
    host
}

/// Runs `f` with the file access of the mock project.
fn with_fs<T>(host: &MockHost, f: impl FnOnce(&Fs) -> T) -> T {
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    f(&fs)
}

const P: &str = "/ws/proj";

// ---- SpringBootAdapter.detect ----

fn detect(host: &MockHost, folder: &str) -> Detection {
    SpringBoot.detect(&host.invocation().project().unwrap(), folder)
}

fn not_detected(d: &Detection) -> bool {
    d.context == json!({}) && d.pending.is_empty() && d.defaults == json!({"type": "spring-boot", "typeOptions": {"profiles": ""}})
}

#[test]
fn detect_nothing_in_an_empty_folder() {
    assert!(not_detected(&detect(&host_with(&[]), "proj")));
}

#[test]
fn detect_nothing_for_a_pom_without_spring_boot() {
    assert!(not_detected(&detect(&host_with(&[("proj/pom.xml", "<project><artifactId>nope</artifactId></project>")]), "proj")));
}

#[test]
fn detect_from_a_pom_with_a_starter() {
    let d = detect(&host_with(&[("proj/pom.xml", "<project><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></project>")]), "proj");
    assert_eq!(d.defaults["type"], "spring-boot");
    assert_eq!(d.defaults["typeOptions"]["buildTool"], "maven");
    assert_eq!(d.context["buildTool"], "maven");
}

#[test]
fn detect_from_build_gradle_plugin() {
    let d = detect(&host_with(&[("proj/build.gradle", "plugins { id \"org.springframework.boot\" version \"3.2.0\" }")]), "proj");
    assert_eq!(d.defaults["typeOptions"]["buildTool"], "gradle");
    assert_eq!(d.defaults["typeOptions"]["launchMode"], "gradle");
}

#[test]
fn detect_from_the_annotation_alone() {
    let d = detect(&host_with(&[("proj/pom.xml", "<project/>"), ("proj/src/main/java/com/example/App.java", "package com.example; @SpringBootApplication class App {}")]), "proj");
    assert!(!not_detected(&d));
}

#[test]
fn detect_prefers_maven_when_both_exist() {
    let d = detect(&host_with(&[("proj/pom.xml", "<project><dependency><artifactId>spring-boot-starter</artifactId></dependency></project>"), ("proj/build.gradle", "plugins {}")]), "proj");
    assert_eq!(d.defaults["typeOptions"]["buildTool"], "maven");
}

#[test]
fn annotation_search_is_depth_limited() {
    let h = host_with(&[("proj/pom.xml", "<project/>"), ("proj/src/main/kotlin/a/b/c/d/App.kt", "@SpringBootApplication class App")]);
    assert!(not_detected(&detect(&h, "proj")), "4 directories below src/main/kotlin is too deep");
    let h = host_with(&[("proj/pom.xml", "<project/>"), ("proj/src/main/kotlin/a/b/c/App.kt", "@SpringBootApplication class App")]);
    assert!(!not_detected(&detect(&h, "proj")));
}

#[test]
fn detect_defaults_and_context_of_a_maven_project() {
    let h = host_with(&[
        ("proj/pom.xml", "<project><artifactId>spring-boot-starter</artifactId></project>"),
        ("proj/src/main/java/com/x/App.java", "package com.x;\n@SpringBootApplication\npublic class App { public static void main(String[] a) {} }"),
        ("proj/src/main/resources/application.properties", "server.port=8085\n"),
    ]);
    let d = detect(&h, "proj");
    assert_eq!(
        d.defaults,
        json!({"type": "spring-boot", "typeOptions": {
            "launchMode": "maven", "buildTool": "maven", "gradleCommand": "gradle", "profiles": "", "mainClass": "com.x.App",
            "classpath": "target/classes:target/dependency/*", "jdkPath": "", "module": "", "gradlePath": "", "mavenPath": "", "buildRoot": ""
        }, "port": 8085})
    );
    assert_eq!(d.context["buildRoot"], "/ws/proj");
    assert_eq!(d.context["jdks"], json!([]));
    assert_eq!(d.pending, ["typeOptions.jdkPath", "typeOptions.gradlePath", "typeOptions.mavenPath"]);
}

// ---- build roots ----

#[test]
fn gradle_root_is_the_first_ancestor_with_settings_or_wrapper() {
    let h = host_with(&[("settings.gradle", ""), ("api/build.gradle", "")]);
    assert_eq!(with_fs(&h, |fs| find_gradle_root(fs, "/ws/api")), "/ws");
    let h = host_with(&[("api/gradlew", ""), ("api/build.gradle", "")]);
    assert_eq!(with_fs(&h, |fs| find_gradle_root(fs, "/ws/api")), "/ws/api");
    // Nothing found: the start folder.
    let h = host_with(&[("api/build.gradle", "")]);
    assert_eq!(with_fs(&h, |fs| find_gradle_root(fs, "/ws/api")), "/ws/api");
}

#[test]
fn maven_root_is_the_topmost_reactor_listing_the_module() {
    let h = host_with(&[("pom.xml", "<modules><module> svc </module></modules>"), ("svc/pom.xml", "<modules><module>api</module></modules>"), ("svc/api/pom.xml", "")]);
    assert_eq!(with_fs(&h, |fs| find_maven_root(fs, "/ws/svc/api")), "/ws");
    let h = host_with(&[("pom.xml", "<modules><module>other</module></modules>"), ("api/pom.xml", "")]);
    assert_eq!(with_fs(&h, |fs| find_maven_root(fs, "/ws/api")), "/ws/api");
}

#[test]
fn ancestors_above_the_project_are_read_through_the_shell() {
    let h = host_with(&[("pom.xml", "")]);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    h.on_process("sh", move |args, _| {
        s.borrow_mut().push(args[1].clone());
        Ok(ProcessOutput { status: Some(0), stdout: "<module>ws</module>".into(), stderr: String::new() })
    });
    // `/pom.xml` (above the root) lists `ws`: the reactor root is `/`.
    assert_eq!(with_fs(&h, |fs| find_maven_root(fs, "/ws")), "/");
    assert_eq!(seen.borrow()[0], "cat -- '/pom.xml'");
}

#[test]
fn gradle_module_prefix_per_platform() {
    assert_eq!(gradle_module_prefix("/git/shop", "/git/shop/api"), ":api");
    assert_eq!(gradle_module_prefix("/git/shop", "/git/shop/services/auth"), ":services:auth");
    assert_eq!(gradle_module_prefix("/git/shop", "/git/shop"), "");
    assert_eq!(gradle_module_prefix("/git/shop/", "/git/shop"), "");
    assert_eq!(gradle_module_prefix("/git/shop", "/git/shop2/api"), "");
    assert_eq!(gradle_module_prefix("C:\\git\\shop", "C:\\git\\shop\\services\\auth"), ":services:auth");
}

#[test]
fn gradle_command_follows_the_wrapper() {
    let h = host_with(&[("proj/gradlew", "")]);
    assert_eq!(with_fs(&h, |fs| detect_gradle_command(fs, P)), "./gradlew");
    let h = host_with(&[("proj/gradlew.bat", "")]);
    assert_eq!(with_fs(&h, |fs| detect_gradle_command(fs, P)), "gradle");
}

#[test]
fn wrapper_of_the_gradle_root_wins_and_build_root_is_kept() {
    let h = host_with(&[("gradlew", ""), ("settings.gradle", ""), ("proj/build.gradle", "id 'org.springframework.boot'")]);
    let d = detect(&h, "proj");
    assert_eq!(d.defaults["typeOptions"]["gradleCommand"], "./gradlew");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "/ws");
    assert_eq!(d.context["buildRoot"], "/ws");
}

// ---- findSpringProfiles ----

fn profiles(files: &[(&str, &str)]) -> Vec<String> {
    with_fs(&host_with(files), |fs| find_spring_profiles(fs, P))
}

#[test]
fn profiles_empty_project() {
    assert!(profiles(&[("proj/src/main/java/Foo.java", "class Foo{}")]).is_empty());
}

#[test]
fn profiles_from_application_files() {
    assert_eq!(
        profiles(&[
            ("proj/src/main/resources/application.properties", "x=1"),
            ("proj/src/main/resources/application-dev.properties", "foo=1"),
            ("proj/src/main/resources/application-prod.yml", "foo: 2"),
        ]),
        ["dev", "prod"]
    );
}

#[test]
fn profiles_single_application_variant_without_base() {
    assert_eq!(profiles(&[("proj/src/main/resources/application-dev.properties", "foo=1")]), ["dev"]);
}

#[test]
fn profiles_custom_prefix_with_base_file() {
    assert_eq!(
        profiles(&[
            ("proj/src/main/resources/application.properties", "spring.profiles.active=@x@"),
            ("proj/src/main/resources/queue_watcher.properties", "base=1"),
            ("proj/src/main/resources/queue_watcher-dev.properties", "x=1"),
            ("proj/src/main/resources/queue_watcher-prod.properties", "x=1"),
        ]),
        ["dev", "prod"]
    );
}

#[test]
fn profiles_custom_prefix_with_two_variants() {
    assert_eq!(
        profiles(&[
            ("proj/src/main/resources/application.properties", ""),
            ("proj/src/main/resources/queue_watcher-dev.properties", "x=1"),
            ("proj/src/main/resources/queue_watcher-prod.properties", "x=1"),
        ]),
        ["dev", "prod"]
    );
}

#[test]
fn profiles_reject_a_lone_one_off() {
    assert!(profiles(&[("proj/src/main/resources/schema-users.properties", "x=1")]).is_empty());
}

#[test]
fn profiles_walk_multi_module_layouts() {
    assert_eq!(
        profiles(&[
            ("proj/api/src/main/resources/application-api.properties", "x=1"),
            ("proj/web/src/main/resources/application-web.properties", "x=1"),
        ]),
        ["api", "web"]
    );
}

#[test]
fn profiles_dedupe_and_sort() {
    assert_eq!(
        profiles(&[
            ("proj/a/src/main/resources/application-dev.properties", "x=1"),
            ("proj/b/src/main/resources/application-dev.yml", "x: 1"),
            ("proj/b/src/main/resources/application-prod.properties", "x=1"),
        ]),
        ["dev", "prod"]
    );
}

#[test]
fn profiles_without_resources_dir() {
    assert!(profiles(&[("proj/pom.xml", "<project/>")]).is_empty());
}

#[test]
fn profiles_skip_build_output_and_nested_resources() {
    assert!(profiles(&[("proj/target/classes/resources/application-x.properties", ""), ("proj/build/resources/application-y.properties", "")]).is_empty());
    assert!(profiles(&[("proj/src/main/resources/sub/application-z.properties", "")]).is_empty());
}

#[test]
fn profiles_include_files_the_index_ignores() {
    // `.gitignore`d profile files (application-local.yml) are listed through the shell.
    let h = host_with(&[("proj/src/main/resources/application.yml", "")]);
    h.on_process("sh", |args, _| {
        let out = if args[1] == "ls -1A -- '/ws/proj/src/main/resources' 2>/dev/null" { "application.yml\napplication-local.yml\n" } else { "" };
        Ok(ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    assert_eq!(with_fs(&h, |fs| find_spring_profiles(fs, P)), ["local"]);
}

// ---- findMainClasses ----

fn mains(files: &[(&str, &str)]) -> Vec<super::main_classes::MainClass> {
    with_fs(&host_with(files), |fs| find_main_classes(fs, P))
}

#[test]
fn main_classes_none_without_sources() {
    assert!(mains(&[]).is_empty());
}

#[test]
fn main_classes_single_spring_boot_application() {
    let m = mains(&[("proj/src/main/java/com/example/App.java", "package com.example;\n@SpringBootApplication\npublic class App {\n  public static void main(String[] args) {}\n}")]);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].fqn, "com.example.App");
    assert!(m[0].is_spring_boot);
    assert_eq!(m[0].file, "/ws/proj/src/main/java/com/example/App.java");
    assert_eq!(m[0].to_json(), json!({"fqn": "com.example.App", "file": "/ws/proj/src/main/java/com/example/App.java", "isSpringBoot": true}));
}

#[test]
fn main_classes_across_modules_spring_boot_first() {
    let m = mains(&[
        ("proj/util/src/main/java/com/util/Cli.java", "package com.util;\npublic class Cli { public static void main(String[] a) {} }"),
        ("proj/api/src/main/java/com/api/ApiApp.java", "package com.api;\n@SpringBootApplication\npublic class ApiApp { public static void main(String[] a) {} }"),
    ]);
    assert_eq!(m.iter().map(|c| c.fqn.as_str()).collect::<Vec<_>>(), ["com.api.ApiApp", "com.util.Cli"]);
    assert!(m[0].is_spring_boot && !m[1].is_spring_boot);
}

#[test]
fn main_classes_kotlin() {
    let m = mains(&[("proj/src/main/kotlin/com/k/App.kt", "package com.k\n@SpringBootApplication\nclass App\nfun main(args: Array<String>) {}")]);
    assert_eq!(m[0].fqn, "com.k.App");
    assert!(m[0].is_spring_boot);
}

#[test]
fn main_classes_skip_build_dirs() {
    let m = mains(&[
        ("proj/src/main/java/com/a/Good.java", "package com.a; @SpringBootApplication public class Good { public static void main(String[] x) {} }"),
        ("proj/target/classes/com/a/Bad.java", "package com.a; public class Bad { public static void main(String[] x) {} }"),
        ("proj/build/tmp/x.java", "package x; public class Y { public static void main(String[] x) {} }"),
        ("proj/node_modules/foo/src/main/java/a.java", "package a; public class B { public static void main(String[] x) {} }"),
    ]);
    assert_eq!(m.iter().map(|c| c.fqn.as_str()).collect::<Vec<_>>(), ["com.a.Good"]);
}

#[test]
fn main_classes_ignore_classes_without_main() {
    assert!(mains(&[("proj/src/main/java/com/a/Helper.java", "package com.a; public class Helper { public void doThing() {} }")]).is_empty());
}

#[test]
fn main_classes_default_package() {
    let m = mains(&[("proj/src/main/java/App.java", "@SpringBootApplication public class App { public static void main(String[] a) {} }")]);
    assert_eq!(m[0].fqn, "App");
}

// ---- readServerPort / detectSpringBootPort ----

fn server_port(files: &[(&str, &str)], profiles: &str) -> Option<u32> {
    with_fs(&host_with(files), |fs| read_server_port(fs, P, profiles))
}

#[test]
fn server_port_none_without_files() {
    assert_eq!(server_port(&[], ""), None);
}

#[test]
fn server_port_from_application_properties() {
    assert_eq!(server_port(&[("proj/src/main/resources/application.properties", "server.port=8888\n")], ""), Some(8888));
}

#[test]
fn server_port_prefers_the_profile_file() {
    let f = [("proj/src/main/resources/application.properties", "server.port=8080\n"), ("proj/src/main/resources/application-dev.properties", "server.port=8181\n")];
    assert_eq!(server_port(&f, "dev"), Some(8181));
}

#[test]
fn server_port_last_profile_wins() {
    let f = [("proj/src/main/resources/application-dev.properties", "server.port=8181\n"), ("proj/src/main/resources/application-local.properties", "server.port=8282\n")];
    assert_eq!(server_port(&f, "dev,local"), Some(8282));
}

#[test]
fn server_port_falls_back_to_the_base_file() {
    let f = [("proj/src/main/resources/application.properties", "server.port=9090\n"), ("proj/src/main/resources/application-dev.properties", "logging.level.root=DEBUG\n")];
    assert_eq!(server_port(&f, "dev"), Some(9090));
}

#[test]
fn server_port_from_a_nested_module() {
    assert_eq!(server_port(&[("proj/api/src/main/resources/application-dev.properties", "server.port=7777\n")], "dev"), Some(7777));
}

#[test]
fn server_port_yaml_forms() {
    assert_eq!(server_port(&[("proj/src/main/resources/application.yml", "server:\n  port: 5555\n")], ""), Some(5555));
    assert_eq!(server_port(&[("proj/src/main/resources/application.yml", "server.port: 6666\n")], ""), Some(6666));
}

#[test]
fn server_port_ignores_placeholders() {
    assert_eq!(server_port(&[("proj/src/main/resources/application.properties", "server.port=${PORT}\n")], ""), None);
}

#[test]
fn detect_port_reads_the_folder_itself() {
    let h = host_with(&[
        ("proj/src/main/resources/application.yaml", "spring:\n  x: 1\nserver:\n  address: 0.0.0.0\n  port: 8443\n"),
        ("proj/src/main/resources/application-dev.properties", "server.port = 9001\n"),
        ("proj/api/src/main/resources/application.properties", "server.port=7000\n"),
    ]);
    assert_eq!(with_fs(&h, |fs| detect_spring_boot_port(fs, P, None)), Some(8443));
    assert_eq!(with_fs(&h, |fs| detect_spring_boot_port(fs, P, Some("dev, other"))), Some(9001));
    assert_eq!(with_fs(&h, |fs| detect_spring_boot_port(fs, "/ws/proj/api", Some(""))), Some(7000));
}

// ---- hasSpringBootDevTools ----

fn devtools(files: &[(&str, &str)]) -> bool {
    with_fs(&host_with(files), |fs| has_spring_boot_devtools(fs, P))
}

#[test]
fn devtools_detection() {
    assert!(!devtools(&[]));
    assert!(devtools(&[("proj/build.gradle", "dependencies {\n  developmentOnly 'org.springframework.boot:spring-boot-devtools'\n}")]));
    assert!(devtools(&[("proj/build.gradle.kts", "developmentOnly(\"org.springframework.boot:spring-boot-devtools\")")]));
    assert!(devtools(&[("proj/pom.xml", "<dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-devtools</artifactId><optional>true</optional></dependency>")]));
    assert!(devtools(&[("proj/pom.xml", "<dependency>\n<artifactId>  spring-boot-devtools  </artifactId>\n</dependency>")]));
    assert!(!devtools(&[("proj/build.gradle", "implementation 'org.springframework.boot:spring-boot-starter-web'\nimplementation 'org.springframework.boot:spring-boot-starter-data-jpa'")]));
}

// ---- hasCustomLogback ----

fn logback(files: &[(&str, &str)]) -> bool {
    with_fs(&host_with(files), |fs| has_custom_logback(fs, P))
}

#[test]
fn custom_logback_detection() {
    let r = "proj/src/main/resources/";
    assert!(!logback(&[]));
    assert!(logback(&[(&format!("{r}logback-spring.xml"), "<configuration><appender><encoder>\n<pattern>%d %-5level [%thread] %logger - %msg%n</pattern>\n</encoder></appender></configuration>")]));
    assert!(logback(&[(&format!("{r}logback.xml"), "<configuration><encoder><pattern>%msg%n</pattern></encoder></configuration>")]));
    assert!(logback(&[(&format!("{r}log4j2.xml"), "<Configuration><Console name=\"C\"><PatternLayout pattern=\"%d %-5p %c{1} - %m%n\"/></Console></Configuration>")]));
    assert!(!logback(&[(&format!("{r}logback-spring.xml"), "<configuration>\n<include resource=\"org/springframework/boot/logging/logback/base.xml\"/>\n</configuration>")]));
    assert!(logback(&[(&format!("{r}logback-spring.xml"), "<configuration><pattern>foo</pattern></configuration>"), (&format!("{r}logback.xml"), "<configuration/>")]));
    assert!(logback(&[(&format!("{r}log4j2.xml"), "<PATTERNLAYOUT pattern=\"x\"/>")]));
}

// ---- validateBuildProjectPath ----

fn vbp(files: &[(&str, &str)], path: &str, tool: &str) -> BuildPath {
    with_fs(&host_with(files), |fs| validate_build_project_path(fs, path, tool))
}

fn issue(r: BuildPath) -> (String, Option<String>) {
    match r {
        BuildPath::Issue { reason, suggestion } => (reason, suggestion),
        BuildPath::Ok => panic!("expected an issue"),
    }
}

#[test]
fn build_path_pom_at_path() {
    assert_eq!(vbp(&[("api/pom.xml", "<project/>")], "api", "maven"), BuildPath::Ok);
}

#[test]
fn build_path_suggests_the_parent_pom() {
    let (reason, suggestion) = issue(vbp(&[("pom.xml", "<project/>"), ("src/main/java/foo.txt", "x")], "src/main/java", "maven"));
    assert!(reason.contains("pom.xml"), "{reason}");
    assert_eq!(suggestion.as_deref(), Some(""));
}

#[test]
fn build_path_gradle_submodule_with_ancestor_wrapper() {
    assert_eq!(vbp(&[("gradlew", "#!/bin/bash"), ("settings.gradle", "include \"queue-watcher\""), ("queue-watcher/build.gradle", "")], "queue-watcher", "gradle"), BuildPath::Ok);
}

#[test]
fn build_path_gradle_submodule_without_wrapper() {
    assert!(matches!(vbp(&[("orphan/build.gradle", "")], "orphan", "gradle"), BuildPath::Issue { .. }));
}

#[test]
fn build_path_gradle_kts_with_settings() {
    assert_eq!(vbp(&[("mod/build.gradle.kts", ""), ("mod/settings.gradle.kts", "")], "mod", "gradle"), BuildPath::Ok);
}

#[test]
fn build_path_wrapper_alone_is_a_root() {
    assert_eq!(vbp(&[("gradlew", "#!/bin/bash")], "", "gradle"), BuildPath::Ok);
}

#[test]
fn build_path_either_accepts_pom_or_gradle_roots() {
    let f = [("a/pom.xml", ""), ("b/gradlew", "#!/bin/bash"), ("c/settings.gradle", "")];
    for d in ["a", "b", "c"] {
        assert_eq!(vbp(&f, d, "either"), BuildPath::Ok, "{d}");
    }
}

#[test]
fn build_path_either_accepts_a_gradle_submodule() {
    assert_eq!(vbp(&[("gradlew", "#!/bin/bash"), ("submodule/build.gradle", "")], "submodule", "either"), BuildPath::Ok);
}

#[test]
fn build_path_maven_strict() {
    assert!(matches!(vbp(&[("a/build.gradle", "")], "a", "maven"), BuildPath::Issue { .. }));
}

#[test]
fn build_path_nothing_anywhere() {
    let (_, suggestion) = issue(vbp(&[("empty/.gitkeep", "x")], "empty", "maven"));
    assert_eq!(suggestion, None);
}

#[test]
fn build_path_outside_the_workspace() {
    let (reason, _) = issue(vbp(&[], "../outside", "maven"));
    assert!(reason.contains("outside the workspace"), "{reason}");
}

#[test]
fn build_path_blank_is_the_root() {
    assert_eq!(vbp(&[("pom.xml", "")], "", "maven"), BuildPath::Ok);
}

#[test]
fn build_path_settings_anchor() {
    assert_eq!(vbp(&[("settings.gradle", "")], "", "gradle"), BuildPath::Ok);
}

#[test]
fn build_path_deep_dir_without_build_file() {
    let (_, suggestion) = issue(vbp(&[("gradlew", "#!/bin/bash"), ("modules/a/b/c/.empty", "")], "modules/a/b/c", "gradle"));
    assert_eq!(suggestion.as_deref(), Some(""));
}

#[test]
fn build_path_deep_submodule() {
    assert_eq!(vbp(&[("gradlew", "#!/bin/bash"), ("modules/a/build.gradle", "")], "modules/a", "gradle"), BuildPath::Ok);
}

// ---- JDKs ----

fn sdk(kind: &str, path: &str, home: Option<&str>, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo { kind: kind.into(), name: kind.into(), path: path.into(), version: version.map(Into::into), source: "idea".into(), home: home.map(Into::into), active }
}

/// A shell that answers scripts by exact text (`""` and exit 1 for anything else); records them.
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

#[test]
fn jdks_come_from_the_ide_sdks() {
    let h = host_with(&[]);
    h.set_sdks(vec![
        sdk("jdk", "/jdk21/bin/java", Some("/jdk21"), Some("21.0.2"), true),
        sdk("jdk", "/jdk17", None, None, false),
        sdk("jdk", "/jdk21", None, None, false),
    ]);
    let seen = scripted(&h, &[]);
    let project = h.invocation().project().unwrap();
    let jdks = detect_jdks(&project, &[]);
    assert_eq!(jdks.iter().map(|j| j.path.as_str()).collect::<Vec<_>>(), ["/jdk21", "/jdk17"]);
    assert_eq!(jdks[0].version.as_deref(), Some("21.0.2"));
    assert!(seen.borrow().is_empty(), "no PATH probe when the IDE knows JDKs");
}

#[test]
fn jdks_fall_back_to_the_path_probe() {
    let h = host_with(&[]);
    let seen = scripted(
        &h,
        &[
            ("command -v 'java'", "/usr/bin/java\n"),
            ("'readlink' '-f' '/usr/bin/java'", "/usr/lib/jvm/jdk-17/bin/java\n"),
            ("ls -1A -- '/opt/jdk-21/bin' 2>/dev/null", "java\njavac\n"),
            ("ls -1A -- '/usr/lib/jvm/jdk-17/bin' 2>/dev/null", "java\n"),
        ],
    );
    platform::set_for_test(Platform::Linux);
    let project = h.invocation().project().unwrap();
    let env = vec![("JAVA_HOME".to_string(), "/opt/jdk-21".to_string()), ("JDK_HOME".to_string(), "/nope".to_string())];
    let jdks = detect_jdks(&project, &env);
    assert_eq!(jdks.iter().map(|j| j.path.as_str()).collect::<Vec<_>>(), ["/opt/jdk-21", "/usr/lib/jvm/jdk-17"]);
    assert!(!seen.borrow().iter().any(|s| s.contains("java_home")), "java_home -V is macOS only");
}

#[test]
fn mac_fallback_asks_java_home() {
    let h = host_with(&[]);
    h.on_process("sh", |args, _| {
        let s = args.last().unwrap().as_str();
        let (stdout, stderr) = match s {
            "'/usr/libexec/java_home' '-V'" => ("", "Matching Java Virtual Machines (2):\n    21.0.2 (arm64) \"Eclipse Adoptium\" - \"OpenJDK 21\" /Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home\n/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home\n"),
            "ls -1A -- '/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home/bin' 2>/dev/null" => ("java\n", ""),
            _ => ("", ""),
        };
        Ok(ProcessOutput { status: Some(if stdout.is_empty() && stderr.is_empty() { 1 } else { 0 }), stdout: stdout.into(), stderr: stderr.into() })
    });
    let project = h.invocation().project().unwrap();
    let jdks = detect_jdks(&project, &[]);
    assert_eq!(jdks.iter().map(|j| j.path.as_str()).collect::<Vec<_>>(), ["/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"]);
}

#[test]
fn jdk_versions_from_release_file_then_java_version() {
    let h = host_with(&[]);
    h.on_process("sh", |args, _| {
        let s = args.last().unwrap().as_str();
        let (code, stdout, stderr) = match s {
            "cat -- '/a/release'" => (0, "JAVA_VERSION=\"21.0.2\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\n", ""),
            "'/b/bin/java' '-version'" => (0, "", "openjdk version \"17.0.9\" 2023-10-17\nOpenJDK Runtime Environment Zulu17.46+19-CA\n"),
            _ => (1, "", ""),
        };
        Ok(ProcessOutput { status: Some(code), stdout: stdout.into(), stderr: stderr.into() })
    });
    let project = h.invocation().project().unwrap();
    let given = JdkInfo { path: "/c".into(), version: Some("11".into()), vendor: None };
    let out = probe_versions(&project, &[JdkInfo { path: "/a".into(), ..Default::default() }, JdkInfo { path: "/b".into(), ..Default::default() }, given.clone()]);
    assert_eq!(out[0], JdkInfo { path: "/a".into(), version: Some("21.0.2".into()), vendor: Some("Eclipse Adoptium".into()) });
    assert_eq!(out[1], JdkInfo { path: "/b".into(), version: Some("17.0.9".into()), vendor: Some("Zulu".into()) });
    assert_eq!(out[2], given, "a version the IDE gave is kept");
    assert_eq!(out[0].to_json(), json!({"path": "/a", "version": "21.0.2", "vendor": "Eclipse Adoptium"}));
    assert_eq!(out[2].path_only(), json!({"path": "/c"}));
}

#[test]
fn java_version_parsers() {
    assert_eq!(parse_release("JAVA_VERSION=17.0.1\nIMPLEMENTOR=\"\"\n"), (Some("17.0.1".into()), None));
    assert_eq!(parse_java_version("java version \"1.8.0_381\"\nJava(TM) SE Runtime Environment"), (Some("1.8.0_381".into()), None));
    assert_eq!(parse_java_version("openjdk version \"21\" 2023-09-19\nOpenJDK Runtime Environment (build 21+35)"), (Some("21".into()), Some("OpenJDK".into())));
    assert_eq!(parse_java_version("openjdk version \"21.0.1\"\nOpenJDK Runtime Environment Temurin-21.0.1+12"), (Some("21.0.1".into()), Some("Temurin".into())));
    assert_eq!(parse_java_version("nothing"), (None, None));
}

// ---- build tools ----

#[test]
fn maven_from_sdks_and_gradle_from_the_wrapper_cache() {
    let h = host_with(&[]);
    h.set_sdks(vec![sdk("maven", "/opt/maven/bin/mvn", Some("/opt/maven"), Some("3.9.6"), true)]);
    let d = "/Users/u/.gradle/wrapper/dists";
    scripted(
        &h,
        &[
            (&format!("ls -1A -- '{d}' 2>/dev/null"), "gradle-8.5-bin\ngradle-7.6-all\n"),
            (&format!("ls -1A -- '{d}/gradle-8.5-bin' 2>/dev/null"), "abc\n"),
            (&format!("ls -1A -- '{d}/gradle-8.5-bin/abc' 2>/dev/null"), "gradle-8.5\ngradle-8.5-bin.zip.lck\ngradle-8.5-bin.zip.ok\n"),
            (&format!("ls -1A -- '{d}/gradle-7.6-all' 2>/dev/null"), "x1\n"),
            (&format!("ls -1A -- '{d}/gradle-7.6-all/x1' 2>/dev/null"), "gradle-7.6\n"),
        ],
    );
    let project = h.invocation().project().unwrap();
    let bt = detect_build_tools(&project, &[("HOME".into(), "/Users/u".into())]);
    assert_eq!(bt.maven_installs, ["/opt/maven"]);
    assert_eq!(bt.gradle_installs, [format!("{d}/gradle-8.5-bin/abc/gradle-8.5"), format!("{d}/gradle-7.6-all/x1/gradle-7.6")]);
}

#[test]
fn maven_falls_back_to_env_and_path() {
    let h = host_with(&[]);
    platform::set_for_test(Platform::Linux);
    scripted(
        &h,
        &[
            ("ls -1A -- '/opt/apache-maven-3.9.6/bin' 2>/dev/null", "mvn\n"),
            ("command -v 'mvn'", "/usr/bin/mvn\n"),
            ("'readlink' '-f' '/usr/bin/mvn'", "/usr/share/maven/bin/mvn\n"),
            ("ls -1A -- '/usr/share/maven/bin' 2>/dev/null", "mvn\nmvn.cmd\n"),
        ],
    );
    let project = h.invocation().project().unwrap();
    let env = vec![("MAVEN_HOME".to_string(), "/opt/apache-maven-3.9.6".to_string()), ("M2_HOME".to_string(), "/opt/apache-maven-3.9.6".to_string())];
    let bt = detect_build_tools(&project, &env);
    assert_eq!(bt.maven_installs, ["/opt/apache-maven-3.9.6", "/usr/share/maven"]);
    assert!(bt.gradle_installs.is_empty());
}

#[test]
fn windows_wrapper_cache_and_maven_shims() {
    let h = MockHost::install().with_capabilities(&["project.read", "process:powershell"]);
    platform::set_for_test(Platform::Windows);
    let d = "C:\\Users\\u\\.gradle\\wrapper\\dists";
    h.on_process("powershell", move |args, _| {
        let s = args.last().unwrap().clone();
        let lit = |p: &str| format!("Get-ChildItem -Force -Name -LiteralPath '{p}' -ErrorAction SilentlyContinue");
        let out = if s == lit(d) {
            "gradle-8.5-bin\r\n"
        } else if s == lit(&format!("{d}\\gradle-8.5-bin")) {
            "h\r\n"
        } else if s == lit(&format!("{d}\\gradle-8.5-bin\\h")) {
            "gradle-8.5\r\n"
        } else if s == lit("C:\\maven\\bin") {
            "mvn\r\nmvn.cmd\r\n"
        } else {
            ""
        };
        Ok(ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    let project = h.invocation().project().unwrap();
    let bt = detect_build_tools(&project, &[("USERPROFILE".into(), "C:\\Users\\u".into()), ("MAVEN_HOME".into(), "C:\\maven".into())]);
    assert_eq!(bt.gradle_installs, [format!("{d}\\gradle-8.5-bin\\h\\gradle-8.5")]);
    assert_eq!(bt.maven_installs, ["C:\\maven"]);
}

// ---- streaming detection + golden ----

fn fixture_host() -> MockHost {
    let h = host_with(&[]);
    macro_rules! fx {
        ($($p:literal),*) => {
            $( h.add_file(concat!("demo/", $p), include_str!(concat!("../../../tests/fixtures/spring-boot/demo/", $p))); )*
        };
    }
    fx!(
        "settings.gradle",
        "gradlew",
        "build.gradle",
        "api/build.gradle",
        "api/src/main/java/com/example/api/ApiApplication.java",
        "api/src/main/java/com/example/api/tools/Cli.java",
        "api/src/main/resources/application.yml",
        "api/src/main/resources/application-dev.properties",
        "api/src/main/resources/application-prod.yml",
        "api/src/main/resources/logback-spring.xml"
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

fn run_slow(h: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    SpringBoot.detect_slow(&h.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

#[test]
fn fixture_detection_of_a_gradle_submodule() {
    let h = fixture_host();
    let d = detect(&h, "demo/api");
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["launchMode"].as_str(), to["gradleCommand"].as_str(), to["buildRoot"].as_str()), (Some("gradle"), Some("./gradlew"), Some("/ws/demo")));
    assert_eq!(to["mainClass"], "com.example.api.ApiApplication");
    assert_eq!(d.defaults["port"], 8081);
    assert_eq!(d.context["profiles"], json!(["dev", "prod"]));
    assert_eq!(d.context["hasDevTools"], true, "declared once in the root build.gradle");
    assert_eq!(d.context["hasCustomLogback"], true);
}

#[test]
fn slow_detection_streams_jdks_then_versions_then_build_tools() {
    let h = fixture_host();
    let p = run_slow(&h, "demo/api");
    assert_eq!(p.len(), 3);
    assert_eq!(
        p[0].context_patch,
        json!({"jdks": [{"path": "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"}, {"path": "/Users/u/.sdkman/candidates/java/17.0.9-zulu"}]})
    );
    assert_eq!(p[0].defaults_patch, Some(json!({"typeOptions": {"jdkPath": "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"}})));
    assert!(p[0].resolved.is_empty(), "the spinner stays while versions are probed");
    assert_eq!(p[1].context_patch["jdks"][1], json!({"path": "/Users/u/.sdkman/candidates/java/17.0.9-zulu", "version": "17.0.9", "vendor": "Azul Systems, Inc."}));
    assert_eq!(p[1].resolved, ["typeOptions.jdkPath"]);
    assert_eq!(
        p[2].context_patch,
        json!({"gradleInstalls": ["/Users/u/.gradle/wrapper/dists/gradle-8.5-bin/abc/gradle-8.5"], "mavenInstalls": ["/opt/homebrew/opt/maven/libexec"]})
    );
    assert_eq!(
        p[2].defaults_patch,
        Some(json!({"typeOptions": {"gradlePath": "/Users/u/.gradle/wrapper/dists/gradle-8.5-bin/abc/gradle-8.5", "mavenPath": "/opt/homebrew/opt/maven/libexec"}}))
    );
    assert_eq!(p[2].resolved, ["typeOptions.gradlePath", "typeOptions.mavenPath"]);
}

#[test]
fn slow_detection_without_jdks_clears_the_spinner() {
    let h = host_with(&[("proj/pom.xml", "<artifactId>spring-boot-starter</artifactId>")]);
    scripted(&h, &[]);
    let p = run_slow(&h, "proj");
    assert_eq!(p[0].context_patch, json!({"jdks": []}));
    assert_eq!(p[0].defaults_patch, None);
    assert_eq!((p[1].context_patch.clone(), p[1].resolved.clone()), (json!({}), vec!["typeOptions.jdkPath".to_string()]));
    assert_eq!(p[2].defaults_patch, Some(json!({"typeOptions": {"gradlePath": "", "mavenPath": ""}})));
}

#[test]
fn slow_detection_bails_outside_spring_boot() {
    let h = host_with(&[("proj/pom.xml", "<project/>")]);
    assert!(run_slow(&h, "proj").is_empty());
}

/// The editor's context after detection and every streaming patch.
#[test]
fn spring_boot_context_golden() {
    let h = fixture_host();
    let mut ctx = detect(&h, "demo/api").context;
    for p in run_slow(&h, "demo/api") {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let keys: Vec<&str> = ctx.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["buildTool", "gradleCommand", "mainClasses", "jdks", "gradleInstalls", "mavenInstalls", "buildRoot", "profiles", "hasDevTools", "hasCustomLogback", "classpath"]
    );
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/spring-boot.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}

#[test]
fn suggested_classpath_per_build_tool_and_platform() {
    assert_eq!(suggest_classpath(BuildTool::Maven, Platform::Mac), "target/classes:target/dependency/*");
    assert_eq!(suggest_classpath(BuildTool::Gradle, Platform::Windows), "build/classes/java/main;build/libs/*");
    let _ = Value::Null;
}
