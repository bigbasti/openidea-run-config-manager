//! Detection: ports of `test/QuarkusAdapter.detect.test.ts` and `test/findQuarkusProfiles.test.ts`,
//! plus the port detection of `detectQuarkusPort`, the build roots, the streaming patches and the
//! golden context. TS `/proj` is the project folder `proj` of a project rooted at `/ws`.

use openidea_plugin::mock::MockHost;
use openidea_plugin::SdkInfo;
use serde_json::json;

use super::detect::*;
use super::tests_support::scripted;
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

fn detect(host: &MockHost, folder: &str) -> Detection {
    Quarkus.detect(&host.invocation().project().unwrap(), folder)
}

fn is_detected(d: &Detection) -> bool {
    d.context != json!({})
}

fn profiles(host: &MockHost, folder: &str) -> Vec<String> {
    let project = host.invocation().project().unwrap();
    find_quarkus_profiles(&Fs::new(&project), &Fs::new(&project).abs(folder))
}

// ---- QuarkusAdapter.detect ----

#[test]
fn detect_nothing_in_an_empty_folder() {
    let d = detect(&host_with(&[]), "proj");
    assert!(!is_detected(&d));
    assert!(d.pending.is_empty());
    assert_eq!(d.defaults, json!({"type": "quarkus", "typeOptions": {"profile": ""}}));
}

#[test]
fn detect_nothing_for_a_spring_boot_pom() {
    let h = host_with(&[("proj/pom.xml", "<project><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></project>")]);
    assert!(!is_detected(&detect(&h, "proj")));
}

#[test]
fn detect_from_a_pom_with_the_quarkus_maven_plugin() {
    let h = host_with(&[("proj/pom.xml", "<project><build><plugins><plugin><artifactId>quarkus-maven-plugin</artifactId></plugin></plugins></build></project>")]);
    let d = detect(&h, "proj");
    assert!(is_detected(&d));
    assert_eq!(d.defaults["type"], "quarkus");
    assert_eq!(d.defaults["typeOptions"]["buildTool"], "maven");
    assert_eq!(d.defaults["typeOptions"]["launchMode"], "maven");
}

#[test]
fn detect_from_a_pom_referencing_io_quarkus() {
    let h = host_with(&[("proj/pom.xml", "<project><dependency><groupId>io.quarkus</groupId><artifactId>quarkus-core</artifactId></dependency></project>")]);
    assert!(is_detected(&detect(&h, "proj")));
}

#[test]
fn detect_from_a_build_gradle_applying_the_quarkus_plugin() {
    let h = host_with(&[("proj/build.gradle", "plugins { id \"io.quarkus\" version \"3.5.0\" }")]);
    let d = detect(&h, "proj");
    assert!(is_detected(&d));
    assert_eq!(d.defaults["typeOptions"]["buildTool"], "gradle");
    assert_eq!(d.defaults["typeOptions"]["launchMode"], "gradle");
}

#[test]
fn detect_from_a_build_gradle_kts_with_the_quarkus_bom() {
    let h = host_with(&[("proj/build.gradle.kts", "dependencies { implementation(enforcedPlatform(\"io.quarkus:quarkus-bom:3.5.0\")) }")]);
    assert!(is_detected(&detect(&h, "proj")));
}

#[test]
fn detect_falls_back_to_quarkus_keys_in_application_properties() {
    let h = host_with(&[("proj/pom.xml", "<project/>"), ("proj/src/main/resources/application.properties", "quarkus.http.port=8081\nquarkus.log.level=INFO\n")]);
    assert!(is_detected(&detect(&h, "proj")));
}

#[test]
fn detect_from_yaml_with_a_top_level_quarkus_block() {
    let h = host_with(&[("proj/build.gradle", "plugins {}"), ("proj/src/main/resources/application.yml", "quarkus:\n  http:\n    port: 8081\n")]);
    assert!(is_detected(&detect(&h, "proj")));
}

#[test]
fn a_build_file_and_properties_without_quarkus_are_not_detected() {
    let h = host_with(&[("proj/pom.xml", "<project/>"), ("proj/src/main/resources/application.properties", "server.port=8081\nspring.x=1\n")]);
    assert!(!is_detected(&detect(&h, "proj")));
    // `quarkus.` must start the line.
    let h = host_with(&[("proj/pom.xml", "<project/>"), ("proj/src/main/resources/application.properties", "# quarkus.x=1\nmy.quarkus.y=2\n")]);
    assert!(!is_detected(&detect(&h, "proj")));
}

#[test]
fn defaults_have_debug_port_5005_and_color_output_on() {
    let h = host_with(&[("proj/pom.xml", "<project><dependency><groupId>io.quarkus</groupId></dependency></project>")]);
    let d = detect(&h, "proj");
    assert_eq!(
        d.defaults,
        json!({"type": "quarkus", "typeOptions": {
            "launchMode": "maven", "buildTool": "maven", "gradleCommand": "gradle", "profile": "", "jdkPath": "", "module": "",
            "gradlePath": "", "mavenPath": "", "buildRoot": "", "debugPort": 5005, "colorOutput": true}})
    );
    assert_eq!(d.pending, ["typeOptions.jdkPath", "typeOptions.gradlePath", "typeOptions.mavenPath"]);
    let keys: Vec<&str> = d.context.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["buildTool", "gradleCommand", "jdks", "gradleInstalls", "mavenInstalls", "buildRoot", "profiles"]);
}

#[test]
fn a_pom_wins_over_gradle_and_the_gradle_wrapper_is_detected() {
    let h = host_with(&[("proj/pom.xml", "<project>io.quarkus</project>"), ("proj/build.gradle", "x"), ("proj/gradlew", "#!/bin/sh")]);
    let d = detect(&h, "proj");
    assert_eq!(d.defaults["typeOptions"]["buildTool"], "maven");
    assert_eq!(d.context["gradleCommand"], "./gradlew", "`detectGradleCommand` looks at the folder whatever the build tool");
    let h = host_with(&[("proj/build.gradle", "id 'io.quarkus'"), ("proj/gradlew", "#!/bin/sh")]);
    let d = detect(&h, "proj");
    assert_eq!((d.context["gradleCommand"].as_str(), d.defaults["typeOptions"]["gradleCommand"].as_str()), (Some("./gradlew"), Some("./gradlew")));
}

#[test]
fn build_root_is_blank_in_the_defaults_when_it_is_the_project() {
    let h = host_with(&[("proj/pom.xml", "io.quarkus")]);
    let d = detect(&h, "proj");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "");
    assert_eq!(d.context["buildRoot"], "/ws/proj");
}

#[test]
fn maven_module_resolves_the_reactor_root() {
    let h = host_with(&[("pom.xml", "<modules><module>proj</module></modules>"), ("proj/pom.xml", "io.quarkus")]);
    let d = detect(&h, "proj");
    assert_eq!(d.context["buildRoot"], "/ws");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "/ws");
}

#[test]
fn detect_reads_the_port_of_the_application_file() {
    let h = host_with(&[("proj/pom.xml", "io.quarkus"), ("proj/src/main/resources/application.properties", "quarkus.http.port=8085\n")]);
    assert_eq!(detect(&h, "proj").defaults["port"], 8085);
    let h = host_with(&[("proj/pom.xml", "io.quarkus")]);
    assert!(detect(&h, "proj").defaults.get("port").is_none());
}

// ---- findQuarkusProfiles ----

#[test]
fn profiles_of_an_empty_project() {
    assert!(profiles(&host_with(&[("proj/src/main/java/Foo.java", "class Foo{}")]), "proj").is_empty());
    assert!(profiles(&host_with(&[("proj/pom.xml", "<project/>")]), "proj").is_empty(), "no resources directory");
}

#[test]
fn profiles_from_application_profile_filenames() {
    let h = host_with(&[
        ("proj/src/main/resources/application.properties", "quarkus.log.level=INFO"),
        ("proj/src/main/resources/application-dev.properties", "foo=1"),
        ("proj/src/main/resources/application-prod.yml", "foo: 2"),
    ]);
    assert_eq!(profiles(&h, "proj"), ["dev", "prod"]);
}

#[test]
fn profiles_from_percent_prefixed_property_keys() {
    let h = host_with(&[(
        "proj/src/main/resources/application.properties",
        "quarkus.log.level=INFO\n%dev.quarkus.http.port=8081\n%prod.quarkus.http.port=8080\n%staging.quarkus.log.level=DEBUG",
    )]);
    assert_eq!(profiles(&h, "proj"), ["dev", "prod", "staging"]);
}

#[test]
fn profiles_from_top_level_percent_blocks_in_yaml() {
    let h = host_with(&[(
        "proj/src/main/resources/application.yml",
        "quarkus:\n  http:\n    port: 8080\n\"%dev\":\n  quarkus:\n    http:\n      port: 8081\n",
    )]);
    assert!(profiles(&h, "proj").contains(&"dev".to_string()));
    let h = host_with(&[("proj/src/main/resources/application.yaml", "%test:\n  a: 1\n")]);
    assert_eq!(profiles(&h, "proj"), ["test"]);
}

#[test]
fn profiles_are_deduped_and_sorted() {
    let h = host_with(&[
        ("proj/src/main/resources/application.properties", "%dev.foo=1\n%staging.foo=2\n"),
        ("proj/src/main/resources/application-dev.yml", "x: 1"),
        ("proj/src/main/resources/application-prod.properties", "x=1"),
    ]);
    assert_eq!(profiles(&h, "proj"), ["dev", "prod", "staging"]);
}

#[test]
fn profiles_walk_multi_module_layouts() {
    let h = host_with(&[
        ("proj/api/src/main/resources/application-api.properties", "x=1"),
        ("proj/web/src/main/resources/application-web.properties", "x=1"),
    ]);
    assert_eq!(profiles(&h, "proj"), ["api", "web"]);
}

#[test]
fn profiles_split_multi_profile_prefixes() {
    let h = host_with(&[("proj/src/main/resources/application.properties", "%\"dev,test\".foo=1\n")]);
    assert_eq!(profiles(&h, "proj"), ["dev", "test"]);
}

#[test]
fn profiles_skip_build_output_and_other_prefixes() {
    let h = host_with(&[
        ("proj/target/classes/resources/application-gen.properties", "x=1"),
        ("proj/node_modules/x/resources/application-npm.properties", "x=1"),
        ("proj/src/main/resources/logback-spring.xml", "<x/>"),
        ("proj/src/main/resources/other-thing.properties", "x=1"),
        ("proj/src/main/resources/application-real.properties", "x=1"),
    ]);
    assert_eq!(profiles(&h, "proj"), ["real"]);
}

#[test]
fn profiles_include_files_the_project_index_ignores() {
    let h = host_with(&[("proj/src/main/resources/application.properties", "x=1")]);
    scripted(&h, &[("ls -1A -- '/ws/proj/src/main/resources' 2>/dev/null", "application.properties\napplication-local.yml\n")]);
    assert_eq!(profiles(&h, "proj"), ["local"]);
}

// ---- detectQuarkusPort ----

fn port(files: &[(&str, &str)], profile: Option<&str>) -> Option<u32> {
    let h = host_with(files);
    let project = h.invocation().project().unwrap();
    let fs = Fs::new(&project);
    detect_quarkus_port(&fs, &fs.abs("proj"), profile)
}

#[test]
fn port_from_properties_with_and_without_a_profile() {
    let f = [("proj/src/main/resources/application.properties", "# c\nquarkus.http.port=8080\n%dev.quarkus.http.port = 8181\n")];
    assert_eq!(port(&f, None), Some(8080));
    assert_eq!(port(&f, Some("dev")), Some(8181));
    assert_eq!(port(&f, Some("prod")), Some(8080), "unprefixed fallback");
    assert_eq!(port(&[("proj/src/main/resources/application.properties", "quarkus.log=1\n")], None), None);
}

#[test]
fn port_placeholder_default_and_unparsable_values() {
    let one = |t: &'static str| port(&[("proj/src/main/resources/application.properties", t)], None);
    assert_eq!(one("quarkus.http.port=${PORT:9090}\n"), Some(9090));
    assert_eq!(one("quarkus.http.port=${PORT}\n"), None);
    assert_eq!(one("quarkus.http.port=abc\n"), None);
    assert_eq!(one("quarkus.http.port=0\n"), None);
}

#[test]
fn port_from_yaml_nested_flat_and_profile_blocks() {
    let nested = [("proj/src/main/resources/application.yml", "quarkus:\n  http:\n    port: 8082\n")];
    assert_eq!(port(&nested, None), Some(8082));
    let flat = [("proj/src/main/resources/application.yml", "quarkus.http.port: 8083\n")];
    assert_eq!(port(&flat, None), Some(8083));
    let blocks = [("proj/src/main/resources/application.yml", "quarkus:\n  http:\n    port: 8080\n\"%dev\":\n  quarkus:\n    http:\n      port: 8181\n")];
    assert_eq!(port(&blocks, Some("dev")), Some(8181));
    assert_eq!(port(&blocks, None), Some(8080));
    assert_eq!(port(&blocks, Some("other")), Some(8080));
    let crlf = [("proj/src/main/resources/application.yaml", "quarkus:\r\n  http:\r\n    port: 8084\r\n")];
    assert_eq!(port(&crlf, None), Some(8084));
}

#[test]
fn port_properties_win_over_yaml_fallbacks_but_a_profile_match_wins_overall() {
    let f = [
        ("proj/src/main/resources/application.properties", "quarkus.http.port=8080\n"),
        ("proj/src/main/resources/application.yml", "\"%dev\":\n  quarkus:\n    http:\n      port: 8999\n"),
    ];
    assert_eq!(port(&f, None), Some(8080));
    assert_eq!(port(&f, Some("dev")), Some(8999));
}

// ---- tools, streaming, golden ----

fn sdk(kind: &str, path: &str, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo { kind: kind.into(), name: kind.into(), path: path.into(), version: version.map(Into::into), source: "idea".into(), home: None, active }
}

fn fixture_host() -> MockHost {
    let h = host_with(&[]);
    macro_rules! fx {
        ($($p:literal),*) => {
            $( h.add_file(concat!("demo/", $p), include_str!(concat!("../../../tests/fixtures/quarkus/demo/", $p))); )*
        };
    }
    fx!(
        "settings.gradle",
        "gradlew",
        "build.gradle",
        "api/build.gradle",
        "api/src/main/java/com/example/Greeting.java",
        "api/src/main/resources/application.properties",
        "api/src/main/resources/application-prod.yml"
    );
    h.set_sdks(vec![
        sdk("jdk", "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home", Some("21.0.2"), true),
        sdk("maven", "/opt/homebrew/opt/maven/libexec", Some("3.9.6"), false),
    ]);
    let d = "/Users/u/.gradle/wrapper/dists";
    scripted(
        &h,
        &[
            ("env", "HOME=/Users/u\n"),
            (&format!("ls -1A -- '{d}' 2>/dev/null"), "gradle-8.5-bin\n"),
            (&format!("ls -1A -- '{d}/gradle-8.5-bin' 2>/dev/null"), "abc\n"),
            (&format!("ls -1A -- '{d}/gradle-8.5-bin/abc' 2>/dev/null"), "gradle-8.5\n"),
        ],
    );
    h
}

fn run_slow(h: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    Quarkus.detect_slow(&h.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

#[test]
fn fixture_detection_of_a_gradle_submodule() {
    let h = fixture_host();
    let d = detect(&h, "demo/api");
    let to = &d.defaults["typeOptions"];
    assert_eq!((to["launchMode"].as_str(), to["gradleCommand"].as_str(), to["buildRoot"].as_str()), (Some("gradle"), Some("./gradlew"), Some("/ws/demo")));
    assert_eq!(d.defaults["port"], 8080);
    assert_eq!(d.context["profiles"], json!(["dev", "prod", "staging", "test"]));
}

#[test]
fn slow_detection_streams_jdks_then_versions_then_build_tools() {
    let h = fixture_host();
    let p = run_slow(&h, "demo/api");
    assert_eq!(p.len(), 3);
    assert_eq!(p[0].defaults_patch, Some(json!({"typeOptions": {"jdkPath": "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"}})));
    assert_eq!(p[1].resolved, ["typeOptions.jdkPath"]);
    assert_eq!(p[2].resolved, ["typeOptions.gradlePath", "typeOptions.mavenPath"]);
    assert_eq!(p[2].context_patch["mavenInstalls"], json!(["/opt/homebrew/opt/maven/libexec"]));
}

#[test]
fn slow_detection_bails_outside_quarkus() {
    let h = host_with(&[("proj/pom.xml", "<project/>")]);
    assert!(run_slow(&h, "proj").is_empty());
}

/// The editor's context after detection and every streaming patch.
#[test]
fn quarkus_context_golden() {
    let h = fixture_host();
    let mut ctx = detect(&h, "demo/api").context;
    for p in run_slow(&h, "demo/api") {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let keys: Vec<&str> = ctx.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["buildTool", "gradleCommand", "jdks", "gradleInstalls", "mavenInstalls", "buildRoot", "profiles"]);
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/quarkus.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}
