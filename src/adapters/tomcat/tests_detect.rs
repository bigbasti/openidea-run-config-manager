//! Detection: ports of `test/detectTomcat.test.ts` (installs through the shell probes instead of
//! temp directories and `process.env`; artifacts with project files), the candidate directories of
//! each platform, `detect()`, the streaming patches and the golden context. TS `/proj` is the
//! project folder `proj` of a project rooted at `/ws`.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{ProcessOutput, SdkInfo};
use serde_json::json;

use super::detect::*;
use super::*;
use crate::util::platform::{self, Platform};

fn host_on(p: Platform, files: &[(&str, &str)]) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "process:powershell", "build.read"]);
    host.set_project_root(Some(if p.is_windows() { "C:\\ws" } else { "/ws" }));
    platform::set_for_test(p);
    for (f, t) in files {
        add(&host, f, t);
    }
    host
}

/// A project file and its folders (the mock knows only the folders it is told about).
fn add(host: &MockHost, path: &str, text: &str) {
    host.add_file(path, text);
    let mut dir = path;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        host.add_dir(parent);
        dir = parent;
    }
}

/// The platform shell answers scripts by exact text (`""`, exit 1 for anything else); records them.
fn scripted(host: &MockHost, p: Platform, answers: &[(String, &str)]) -> Rc<RefCell<Vec<String>>> {
    let answers: Vec<(String, String)> = answers.iter().map(|(a, b)| (a.clone(), b.to_string())).collect();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process(p.shell_program(), move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script.clone());
        Ok(match answers.iter().find(|(k, _)| *k == script) {
            Some((_, v)) => ProcessOutput { status: Some(0), stdout: v.clone(), stderr: String::new() },
            None => ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() },
        })
    });
    seen
}

fn ls(path: &str) -> String {
    format!("ls -1A -- '{path}' 2>/dev/null")
}

fn gci(path: &str) -> String {
    format!("Get-ChildItem -Force -Name -LiteralPath '{path}' -ErrorAction SilentlyContinue")
}

fn readlink(path: &str) -> String {
    format!("'readlink' '-f' '{path}'")
}

/// `makeTomcat`: the listings of a valid install (`conf/server.xml`, `bin/catalina.sh`).
fn tomcat_at(root: &str) -> Vec<(String, &'static str)> {
    vec![(ls(&format!("{root}/conf")), "server.xml\nweb.xml\n"), (ls(&format!("{root}/bin")), "catalina.sh\nstartup.sh\n")]
}

fn installs(h: &MockHost, env: &[(&str, &str)], p: Platform) -> Vec<String> {
    let env: Vec<(String, String)> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    detect_tomcat_installs(&h.invocation().project().unwrap(), &env, p)
}

// ---- detectTomcatInstalls ----

#[test]
fn catalina_home_pointing_at_a_valid_install_is_detected() {
    let h = host_on(Platform::Mac, &[]);
    scripted(&h, Platform::Mac, &tomcat_at("/t/apache-tomcat-10.1.35"));
    assert_eq!(installs(&h, &[("CATALINA_HOME", "/t/apache-tomcat-10.1.35")], Platform::Mac), ["/t/apache-tomcat-10.1.35"]);
}

#[test]
fn catalina_home_with_no_server_xml_is_rejected() {
    let h = host_on(Platform::Mac, &[]);
    scripted(&h, Platform::Mac, &[(ls("/t/fake-tomcat/bin"), "catalina.sh\n")]);
    assert!(installs(&h, &[("CATALINA_HOME", "/t/fake-tomcat")], Platform::Mac).is_empty());
}

#[test]
fn tomcat_home_alongside_catalina_home_both_kept_when_distinct() {
    let h = host_on(Platform::Mac, &[]);
    let mut a = tomcat_at("/t/a-tomcat");
    a.extend(tomcat_at("/t/b-tomcat"));
    scripted(&h, Platform::Mac, &a);
    assert_eq!(installs(&h, &[("CATALINA_HOME", "/t/a-tomcat"), ("TOMCAT_HOME", "/t/b-tomcat")], Platform::Mac), ["/t/a-tomcat", "/t/b-tomcat"]);
}

#[test]
fn symlinked_install_dedupes_against_its_real_path() {
    let h = host_on(Platform::Mac, &[]);
    let mut a = tomcat_at("/t/real-tomcat");
    a.extend(tomcat_at("/t/shim-tomcat"));
    a.push((readlink("/t/real-tomcat"), "/t/real-tomcat\n"));
    a.push((readlink("/t/shim-tomcat"), "/t/real-tomcat\n"));
    scripted(&h, Platform::Mac, &a);
    // The real path appears once; the symlinked alias collapses onto it.
    assert_eq!(installs(&h, &[("CATALINA_HOME", "/t/real-tomcat"), ("TOMCAT_HOME", "/t/shim-tomcat")], Platform::Mac), ["/t/real-tomcat"]);
}

#[test]
fn catalina_on_the_path_resolves_to_its_home() {
    let h = host_on(Platform::Mac, &[]);
    let home = "/opt/homebrew/Cellar/tomcat/11.0.2/libexec";
    let mut a = tomcat_at(home);
    a.push(("command -v 'catalina.sh'".into(), "/opt/homebrew/bin/catalina.sh\n"));
    a.push((readlink("/opt/homebrew/bin/catalina.sh"), "/opt/homebrew/Cellar/tomcat/11.0.2/libexec/bin/catalina.sh\n"));
    scripted(&h, Platform::Mac, &a);
    assert_eq!(installs(&h, &[], Platform::Mac), [home]);
}

#[test]
fn mac_candidates_rcm_sdkman_brew_and_fixed_roots() {
    let h = host_on(Platform::Mac, &[]);
    let found = [
        "/Users/u/.sdkman/candidates/tomcat/10.1.30",
        "/Users/u/.rcm/tomcats/apache-tomcat-11.0.22",
        "/opt/homebrew/opt/tomcat/libexec",
        "/opt/homebrew/opt/tomcat@9/libexec",
        "/opt/apache-tomcat-9.0.98",
        "/Users/u/apache-tomcat-10.1.35",
    ];
    let mut a: Vec<(String, &str)> = found.iter().flat_map(|f| tomcat_at(f)).collect();
    a.push((ls("/Users/u/.sdkman/candidates/tomcat"), "10.1.30\n"));
    a.push((ls("/Users/u/.rcm/tomcats"), "apache-tomcat-11.0.22\n"));
    a.push((ls("/opt/homebrew/opt"), "maven\ntomcat\ntomcat@9\ntomcat-native\n"));
    a.push((ls("/opt"), "homebrew\napache-tomcat-9.0.98\n"));
    a.push((ls("/Users/u"), "Documents\napache-tomcat-10.1.35\n"));
    let seen = scripted(&h, Platform::Mac, &a);
    assert_eq!(installs(&h, &[("HOME", "/Users/u")], Platform::Mac), found);
    let seen = seen.borrow();
    for dir in ["/Users/u/.asdf/installs/tomcat", "/usr/local/opt", "/usr/share", "/usr/lib", "/var/lib", "/snap"] {
        assert!(seen.contains(&ls(dir)), "{dir} is scanned");
    }
    assert!(!seen.iter().any(|s| s.contains("Program Files")), "no Windows roots on macOS");
    assert!(!seen.contains(&ls("/opt/homebrew/opt/maven/libexec/conf")), "names are matched before probing");
}

#[test]
fn linux_has_no_homebrew_scan() {
    let h = host_on(Platform::Linux, &[]);
    let mut a = tomcat_at("/usr/share/tomcat10");
    a.push((ls("/usr/share"), "tomcat10\nzoneinfo\n"));
    let seen = scripted(&h, Platform::Linux, &a);
    assert_eq!(installs(&h, &[("HOME", "/home/u")], Platform::Linux), ["/usr/share/tomcat10"]);
    assert!(seen.borrow().contains(&ls("/home/u/.rcm/tomcats")));
    assert!(!seen.borrow().contains(&ls("/opt/homebrew/opt")));
}

#[test]
fn windows_candidates_program_files_and_local_app_data() {
    let h = host_on(Platform::Windows, &[]);
    let pf = "C:\\Program Files\\Apache Software Foundation";
    let a: Vec<(String, &str)> = vec![
        (gci(pf), "Tomcat 10.1\r\n"),
        (gci(&format!("{pf}\\Tomcat 10.1\\conf")), "server.xml\r\n"),
        (gci(&format!("{pf}\\Tomcat 10.1\\bin")), "catalina.bat\r\nTomcat10.exe\r\n"),
        (gci("C:\\Users\\u\\AppData\\Local\\rcm\\tomcats"), "apache-tomcat-11.0.22\r\n"),
        (gci("C:\\Users\\u\\AppData\\Local\\rcm\\tomcats\\apache-tomcat-11.0.22\\conf"), "server.xml\r\n"),
        (gci("C:\\Users\\u\\AppData\\Local\\rcm\\tomcats\\apache-tomcat-11.0.22\\bin"), "catalina.bat\r\ncatalina.sh\r\n"),
    ];
    let seen = scripted(&h, Platform::Windows, &a);
    let env = [("USERPROFILE", "C:\\Users\\u"), ("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local")];
    assert_eq!(installs(&h, &env, Platform::Windows), ["C:\\Users\\u\\AppData\\Local\\rcm\\tomcats\\apache-tomcat-11.0.22", &format!("{pf}\\Tomcat 10.1")]);
    let seen = seen.borrow();
    assert!(seen.contains(&"(Get-Command 'catalina.bat' -ErrorAction SilentlyContinue).Source".to_string()));
    for dir in ["C:\\Program Files (x86)\\Apache Software Foundation", "C:\\apache-tomcat", "C:\\Users\\u", "C:\\Users\\u\\.sdkman\\candidates\\tomcat"] {
        assert!(seen.contains(&gci(dir)), "{dir} is scanned");
    }
    assert!(!seen.iter().any(|s| s.contains("'/opt") || s.contains("homebrew") || s.contains("readlink")), "{seen:?}");
}

#[test]
fn windows_rcm_dir_without_local_app_data_falls_back_to_the_profile() {
    let h = host_on(Platform::Windows, &[]);
    let seen = scripted(&h, Platform::Windows, &[]);
    assert!(installs(&h, &[("USERPROFILE", "C:\\Users\\u")], Platform::Windows).is_empty());
    assert!(seen.borrow().contains(&gci("C:\\Users\\u\\AppData\\Local\\rcm\\tomcats")));
}

// ---- findTomcatArtifacts ----

fn artifacts(h: &MockHost, folder: &str) -> Vec<Artifact> {
    let project = h.invocation().project().unwrap();
    let fs = Fs::new(&project);
    find_tomcat_artifacts(&fs, &fs.abs(folder))
}

#[test]
fn finds_gradle_war() {
    let h = host_on(Platform::Mac, &[("proj/build/libs/app-1.0.war", "")]);
    scripted(&h, Platform::Mac, &[(ls("/ws/proj/build/libs"), "app-1.0.war\n")]);
    let out = artifacts(&h, "proj");
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].kind, out[0].path.as_str(), out[0].label.as_str()), ("war", "/ws/proj/build/libs/app-1.0.war", "app-1.0.war (war)"));
}

#[test]
fn finds_exploded_web_app_under_build_exploded() {
    let h = host_on(Platform::Mac, &[("proj/build/exploded/app/WEB-INF/web.xml", "")]);
    scripted(&h, Platform::Mac, &[(ls("/ws/proj/build/exploded"), "app\n")]);
    let out = artifacts(&h, "proj");
    assert!(out.iter().any(|c| c.kind == "exploded" && c.path == "/ws/proj/build/exploded/app" && c.label == "app (exploded)"), "{out:?}");
}

#[test]
fn finds_maven_target_war() {
    let h = host_on(Platform::Mac, &[("proj/target/app-SNAPSHOT.war", ""), ("proj/target/classes/A.class", "")]);
    scripted(&h, Platform::Mac, &[(ls("/ws/proj/target"), "app-SNAPSHOT.war\nclasses\n")]);
    let out = artifacts(&h, "proj");
    assert_eq!(out.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(), ["/ws/proj/target/app-SNAPSHOT.war"], "a directory without WEB-INF is no web app");
}

#[test]
fn both_kinds_are_discovered() {
    let h = host_on(Platform::Mac, &[("proj/build/libs/app.war", ""), ("proj/build/exploded/app.war/WEB-INF/web.xml", "")]);
    scripted(&h, Platform::Mac, &[(ls("/ws/proj/build/libs"), "app.war\n"), (ls("/ws/proj/build/exploded"), "app.war\n")]);
    let mut kinds: Vec<&str> = artifacts(&h, "proj").iter().map(|a| a.kind).collect();
    kinds.sort();
    assert_eq!(kinds, ["exploded", "war"]);
}

#[test]
fn each_candidate_carries_an_mtime() {
    let h = host_on(Platform::Mac, &[("proj/build/libs/app-1.0.war", "")]);
    scripted(&h, Platform::Mac, &[(ls("/ws/proj/build/libs"), "app-1.0.war\n")]);
    assert!(artifacts(&h, "proj")[0].to_json()["mtime"].is_u64());
}

#[test]
fn missing_output_folders_are_not_listed() {
    let h = host_on(Platform::Mac, &[("proj/build.gradle", "")]);
    let seen = scripted(&h, Platform::Mac, &[]);
    assert!(artifacts(&h, "proj").is_empty());
    assert!(seen.borrow().is_empty(), "no probe for folders that do not exist: {:?}", seen.borrow());
}

// ---- detect / detectStreaming ----

fn detect(h: &MockHost, folder: &str) -> Detection {
    Tomcat.detect(&h.invocation().project().unwrap(), folder)
}

fn fixture_host() -> MockHost {
    let h = host_on(Platform::Mac, &[]);
    macro_rules! fx {
        ($($p:literal),*) => {
            $( add(&h, concat!("zebra/", $p), include_str!(concat!("../../../tests/fixtures/tomcat/zebra/", $p))); )*
        };
    }
    fx!(
        "settings.gradle",
        "gradlew",
        "api/build.gradle",
        "api/src/main/resources/application.yml",
        "api/src/main/resources/application-dev.yml",
        "api/src/main/resources/application-prod.properties"
    );
    add(&h, "zebra/api/build/libs/api-26.07.00.93.war", "");
    h.set_sdks(vec![SdkInfo {
        kind: "jdk".into(),
        name: "jdk".into(),
        path: "/Users/u/.sdkman/candidates/java/21.0.2-tem".into(),
        version: Some("21.0.2".into()),
        source: "idea".into(),
        home: None,
        active: true,
    }]);
    let rcm = "/Users/u/.rcm/tomcats";
    let mut a = tomcat_at(&format!("{rcm}/apache-tomcat-11.0.22"));
    a.push(("env".into(), "HOME=/Users/u\n"));
    a.push((ls(rcm), "apache-tomcat-11.0.22\n"));
    a.push((ls("/ws/zebra/api/build/libs"), "api-26.07.00.93.war\n"));
    let d = "/Users/u/.gradle/wrapper/dists";
    a.push((ls(d), "gradle-8.14.3-bin\n"));
    a.push((ls(&format!("{d}/gradle-8.14.3-bin")), "abc\n"));
    a.push((ls(&format!("{d}/gradle-8.14.3-bin/abc")), "gradle-8.14.3\n"));
    scripted(&h, Platform::Mac, &a);
    h
}

fn run_slow(h: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    Tomcat.detect_slow(&h.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

#[test]
fn every_folder_is_a_tomcat_target() {
    let h = host_on(Platform::Mac, &[]);
    scripted(&h, Platform::Mac, &[]);
    let d = detect(&h, "anything");
    assert_eq!(d.defaults["type"], "tomcat");
    assert_eq!(
        d.defaults["typeOptions"],
        json!({"tomcatHome": "", "jdkPath": "", "httpPort": 8080, "buildProjectPath": "", "buildRoot": "", "buildTool": "gradle",
            "gradleCommand": "./gradlew", "gradlePath": "", "mavenPath": "", "artifactPath": "", "artifactKind": "war",
            "applicationContext": "/", "profiles": "", "vmOptions": "", "reloadable": true, "rebuildOnSave": false})
    );
    assert_eq!(d.context["buildRoot"], "/ws/anything");
    assert_eq!(d.context["hasDevTools"], false);
    assert_eq!(
        d.pending,
        ["typeOptions.artifactPath", "typeOptions.artifactKind", "typeOptions.tomcatHome", "typeOptions.jdkPath", "typeOptions.gradlePath", "typeOptions.mavenPath"]
    );
}

#[test]
fn submodule_detection_fills_the_gradle_root_profiles_and_dev_tools() {
    let h = fixture_host();
    let d = detect(&h, "zebra/api");
    assert_eq!(d.defaults["typeOptions"]["buildRoot"], "/ws/zebra");
    assert_eq!(d.context["buildRoot"], "/ws/zebra");
    assert_eq!(d.context["profiles"], json!(["dev", "prod"]));
    assert_eq!((d.context["hasDevTools"].as_bool(), d.context["hasCustomLogback"].as_bool()), (Some(true), Some(false)));
}

#[test]
fn slow_detection_streams_artifacts_installs_jdks_and_build_tools() {
    let h = fixture_host();
    let p = run_slow(&h, "zebra/api");
    assert_eq!(p.len(), 5, "{p:?}");
    assert_eq!(p[0].resolved, ["typeOptions.artifactPath", "typeOptions.artifactKind"]);
    assert_eq!(p[0].defaults_patch, Some(json!({"typeOptions": {"artifactPath": "/ws/zebra/api/build/libs/api-26.07.00.93.war", "artifactKind": "war"}})));
    assert_eq!(p[1].resolved, ["typeOptions.tomcatHome"]);
    assert_eq!(p[1].defaults_patch, Some(json!({"typeOptions": {"tomcatHome": "/Users/u/.rcm/tomcats/apache-tomcat-11.0.22"}})));
    assert_eq!(p[2].defaults_patch, Some(json!({"typeOptions": {"jdkPath": "/Users/u/.sdkman/candidates/java/21.0.2-tem"}})));
    assert_eq!(p[3].resolved, ["typeOptions.jdkPath"]);
    assert_eq!(p[4].resolved, ["typeOptions.gradlePath", "typeOptions.mavenPath"]);
}

#[test]
fn nothing_found_still_resolves_every_field() {
    let h = host_on(Platform::Mac, &[]);
    scripted(&h, Platform::Mac, &[]);
    let p = run_slow(&h, "proj");
    assert_eq!(p[0].defaults_patch, None);
    assert_eq!(p[1].defaults_patch, None);
    let resolved: Vec<String> = p.iter().flat_map(|x| x.resolved.clone()).collect();
    for f in detect(&h, "proj").pending {
        assert!(resolved.contains(&f), "{f}");
    }
}

/// The editor's context after detection and every streaming patch.
#[test]
fn tomcat_context_golden() {
    let h = fixture_host();
    let mut ctx = detect(&h, "zebra/api").context;
    for p in run_slow(&h, "zebra/api") {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    let keys: Vec<&str> = ctx.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["tomcatInstalls", "jdks", "gradleInstalls", "mavenInstalls", "artifacts", "buildRoot", "profiles", "hasDevTools", "hasCustomLogback"]);
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/tomcat.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}
