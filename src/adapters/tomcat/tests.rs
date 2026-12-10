//! Launch, validation, the watcher and the editor actions. Ports of the Tomcat cases of
//! `test/buildCommandPreview.test.ts` (CATALINA_OPTS), plus `prepareTomcatLaunch` /
//! `generateServerXml` / `deployArtifact` of `tomcatRuntime.ts`. `test/ExecutionService.test.ts`
//! has no Tomcat case. The helper script is also run for real with `/bin/sh` against a fake
//! `gradlew` and `catalina.sh`.

use openidea_plugin::mock::MockHost;
use serde_json::{json, Value};

use super::*;
use crate::launch::render_script;
use crate::util::platform::Platform;

/// `tomcatBase` of `buildCommandPreview.test.ts`.
fn cfg(overrides: Value) -> RunConfig {
    let mut to = json!({"tomcatHome": "/opt/tc", "jdkPath": "", "httpPort": 8080, "buildProjectPath": "", "buildRoot": "",
        "buildTool": "gradle", "gradleCommand": "./gradlew", "gradlePath": "", "mavenPath": "", "artifactPath": "/opt/app.war",
        "artifactKind": "war", "applicationContext": "/", "profiles": "", "vmOptions": "", "reloadable": true, "rebuildOnSave": false});
    if let Some(o) = overrides.get("typeOptions").and_then(Value::as_object) {
        for (k, v) in o {
            to[k] = v.clone();
        }
    }
    let mut c = json!({"id": "eeeeeeee-1111-2222-3333-444444444444", "name": "t", "type": "tomcat", "projectPath": "",
        "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to});
    for (k, v) in overrides.as_object().unwrap() {
        if k != "typeOptions" {
            c[k] = v.clone();
        }
    }
    RunConfig::from_value(c).unwrap()
}

fn to(v: Value) -> RunConfig {
    cfg(json!({ "typeOptions": v }))
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch_on(c: &RunConfig, p: Platform) -> LaunchSpec {
    let _h = MockHost::install();
    Tomcat.launch(c, &ctx_for(p)).unwrap()
}

fn launch(c: &RunConfig) -> LaunchSpec {
    launch_on(c, Platform::Mac)
}

fn env_of(s: &LaunchSpec, k: &str) -> Option<String> {
    s.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.render(Platform::Mac))
}

fn plugin_dir() -> String {
    let _h = MockHost::install();
    host::fs::plugin_dir().unwrap()
}

fn base_for(p: Platform) -> String {
    format!("{}/tomcat-{}-rcm-x", plugin_dir(), fnv1a64_hex(&ctx_for(p).root))
}

fn helper_of(s: &LaunchSpec) -> &str {
    let (_, text) = s.files.iter().find(|(f, _)| f.contains("_tomcat.")).expect("helper file");
    text
}

// ---- CATALINA_BASE, server.xml, catalina ----

#[test]
fn catalina_base_files() {
    let s = launch(&to(json!({"httpPort": 8181})));
    let base = base_for(Platform::Mac);
    let (path, xml) = s.files.iter().find(|(f, _)| f.ends_with("server.xml")).expect("server.xml");
    assert_eq!(path, &format!("{base}/conf/server.xml"));
    assert!(xml.contains(r#"<Connector port="8181" protocol="HTTP/1.1" connectionTimeout="20000" redirectPort="8443" />"#), "{xml}");
    assert!(xml.contains(r#"<Server port="-1" shutdown="SHUTDOWN">"#));
    // The base lives flat in the plugin directory; `_` never occurs in an IDE id, `-` separates.
    assert_eq!(base, format!("{}/tomcat-{}-rcm-x", plugin_dir(), fnv1a64_hex("/ws")));
    assert_eq!(s.cwd, Word::lit(&base), "prepareTomcatLaunch: cwd = CATALINA_BASE");
    assert_eq!(env_of(&s, "CATALINA_BASE"), Some(format!("'{base}'")));
    assert_eq!(env_of(&s, "CATALINA_HOME"), Some("'/opt/tc'".into()));
}

#[test]
fn server_xml_optional_connectors() {
    let xml = runtime::server_xml(8080, Some(8443), Some(8009));
    assert!(xml.contains(r#"  <Connector protocol="org.apache.coyote.http11.Http11NioProtocol" port="8443" SSLEnabled="true" scheme="https" secure="true" />"#));
    assert!(xml.contains(r#"  <Connector protocol="AJP/1.3" port="8009" redirectPort="8443" />"#));
    let xml = runtime::server_xml(8080, Some(9443), None);
    assert!(xml.contains(r#"redirectPort="9443" />"#) && !xml.contains("AJP"));
    let plain = runtime::server_xml(8080, None, None);
    assert!(!plain.contains("SSLEnabled") && !plain.contains("AJP"));
    assert_eq!(plain, include_str!("../../../tests/fixtures/tomcat/server-8080.xml"));
}

#[test]
fn windows_uses_catalina_bat() {
    let win = launch_on(&cfg(json!({})), Platform::Windows);
    let win_helper = format!("{}/launch-{}-rcm-x_tomcat.ps1", plugin_dir(), fnv1a64_hex("C:\\ws"));
    assert_eq!(win.program, Word::lit(&win_helper), "the helper runs in the launch script's PowerShell");
    assert!(win.args.is_empty());
    let text = helper_of(&win);
    assert!(text.trim_end().ends_with("& (Join-Path $env:CATALINA_HOME 'bin\\catalina.bat') run\r\nexit $LASTEXITCODE"), "{text}");
    assert!(!text.contains("catalina.sh"));
    let mac = launch(&cfg(json!({})));
    let helper = format!("{}/launch-{}-rcm-x_tomcat.sh", plugin_dir(), fnv1a64_hex("/ws"));
    assert_eq!((mac.program.clone(), mac.args.clone()), (Word::lit("sh"), vec![Word::lit(&helper)]));
    assert!(helper_of(&mac).trim_end().ends_with("exec \"${CATALINA_HOME%/}/bin/catalina.sh\" run"));
    // The launch script writes the helper before it runs it.
    let script = render_script(&win, "t", Platform::Windows);
    let write = script.find("_tomcat.ps1'").unwrap();
    let run = script.find(&format!("& '{win_helper}'")).unwrap();
    assert!(write < run, "{script}");
}

#[test]
fn deploy_names_follow_the_context() {
    assert_eq!(runtime::deploy_name("/").unwrap(), "ROOT");
    assert_eq!(runtime::deploy_name("").unwrap(), "ROOT");
    assert_eq!(runtime::deploy_name(" / ").unwrap(), "ROOT");
    assert_eq!(runtime::deploy_name("/api").unwrap(), "api");
    assert_eq!(runtime::deploy_name("api").unwrap(), "api");
    assert_eq!(runtime::deploy_name("/api/v1").unwrap(), "api#v1");
    for bad in ["/../etc", "/a/../../b", "a\\b", "/./x"] {
        assert!(runtime::deploy_name(bad).is_err(), "{bad}");
    }
    assert!(helper_of(&launch(&to(json!({"applicationContext": "/demo"})))).contains("name='demo'"));
    let _h = MockHost::install();
    assert!(Tomcat.launch(&to(json!({"applicationContext": "/../x"})), &ctx_for(Platform::Mac)).is_err());
}

// ---- environment (prepareTomcatLaunch) ----

#[test]
fn no_profiles_no_vm_options_no_catalina_opts() {
    let s = launch(&cfg(json!({})));
    assert_eq!(env_of(&s, "CATALINA_OPTS"), None);
    assert_eq!(env_of(&s, "JAVA_HOME"), None);
    assert!(s.path_prepend.is_empty());
}

#[test]
fn selected_profiles_show_up_as_spring_profiles_active() {
    let s = launch(&to(json!({"profiles": "dev,local"})));
    assert_eq!(env_of(&s, "CATALINA_OPTS"), Some("'-Dspring.profiles.active=dev,local'".into()));
}

#[test]
fn vm_options_and_profiles_combine_in_catalina_opts() {
    let s = launch(&to(json!({"profiles": "prod", "vmOptions": "-Xmx2g"})));
    assert_eq!(env_of(&s, "CATALINA_OPTS"), Some("'-Xmx2g -Dspring.profiles.active=prod'".into()));
    // Variables of the VM options resolve.
    let s = launch(&to(json!({"vmOptions": "-Dapp.home=${workspaceFolder} -Dx=${env:X}"})));
    assert_eq!(env_of(&s, "CATALINA_OPTS"), Some("'-Dapp.home=/ws -Dx='\"${X}\"".into()));
}

#[test]
fn jmx_port_enables_jmx_remote() {
    let s = launch(&to(json!({"jmxPort": 1099, "vmOptions": "-Xmx1g"})));
    assert_eq!(
        env_of(&s, "CATALINA_OPTS"),
        Some("'-Xmx1g -Dcom.sun.management.jmxremote -Dcom.sun.management.jmxremote.port=1099 -Dcom.sun.management.jmxremote.host=127.0.0.1 -Dcom.sun.management.jmxremote.ssl=false -Dcom.sun.management.jmxremote.authenticate=false -Djava.rmi.server.hostname=127.0.0.1'".into())
    );
}

#[test]
fn jdk_sets_java_home_and_path() {
    let s = launch(&to(json!({"jdkPath": "/opt/jdk-21/"})));
    assert_eq!(env_of(&s, "JAVA_HOME"), Some("'/opt/jdk-21/'".into()));
    assert_eq!(s.path_prepend, vec![Word::lit("/opt/jdk-21/bin")]);
    let w = launch_on(&to(json!({"jdkPath": "C:\\jdk"})), Platform::Windows);
    assert_eq!(w.path_prepend, vec![Word::lit("C:\\jdk\\bin")]);
}

#[test]
fn color_output_forces_ansi() {
    let s = launch(&to(json!({"colorOutput": true, "profiles": "dev"})));
    assert_eq!(env_of(&s, "CATALINA_OPTS"), Some("'-Dspring.profiles.active=dev -Dspring.output.ansi.enabled=ALWAYS'".into()));
    for (k, v) in [("FORCE_COLOR", "'1'"), ("CLICOLOR_FORCE", "'1'"), ("SPRING_OUTPUT_ANSI_ENABLED", "'ALWAYS'")] {
        assert_eq!(env_of(&s, k).as_deref(), Some(v), "{k}");
    }
    let jto = s.env.iter().find(|(k, _)| k == "JAVA_TOOL_OPTIONS").unwrap().1.clone();
    assert_eq!(jto, Word::lit(&format!("-Dspring.output.ansi.enabled=ALWAYS -Dlogging.pattern.console={COLORED_LOG_PATTERN}")));
    assert!(env_of(&launch(&cfg(json!({}))), "FORCE_COLOR").is_none());
}

#[test]
fn tomcat_home_with_home_and_variables() {
    let s = launch(&to(json!({"tomcatHome": "~/tomcats/t11", "artifactPath": "${workspaceFolder}/api/build/libs/api.war"})));
    assert_eq!(env_of(&s, "CATALINA_HOME"), Some("\"${HOME}\"'/tomcats/t11'".into()));
    assert!(helper_of(&s).contains("artifact='/ws/api/build/libs/api.war'"));
}

// ---- build step (runBuildIfNeeded) ----

#[test]
fn gradle_wrapper_build_walks_up_to_the_gradle_root() {
    let s = launch(&cfg(json!({"projectPath": "api"})));
    let h = helper_of(&s);
    assert!(h.contains("proj='/ws/api'"));
    assert!(h.contains("[ -e \"$d/settings.gradle\" ] || [ -e \"$d/settings.gradle.kts\" ] || [ -e \"$d/gradlew\" ]"), "{h}");
    assert!(h.contains("(cd \"$root\" && exec './gradlew' --console=plain \"$task\"); status=$?"), "{h}");
    let w = helper_of(&launch_on(&cfg(json!({"projectPath": "api"})), Platform::Windows)).to_string();
    assert!(w.contains("& '.\\gradlew.bat' --console=plain $task"), "{w}");
    assert!(w.contains("Test-Path -LiteralPath (Join-Path $d 'settings.gradle')"));
}

#[test]
fn build_root_and_system_gradle() {
    let h = helper_of(&launch(&cfg(json!({"projectPath": "api", "typeOptions": {"buildRoot": "/ws", "gradleCommand": "gradle", "gradlePath": "/opt/gradle-8.5/"}})))).to_string();
    assert!(h.contains("root='/ws'") && !h.contains("settings.gradle"), "{h}");
    assert!(h.contains("exec '/opt/gradle-8.5/bin/gradle' --console=plain \"$task\""), "{h}");
    // System gradle without a build root builds in the project itself (no walk-up).
    let h = helper_of(&launch(&cfg(json!({"projectPath": "api", "typeOptions": {"gradleCommand": "gradle"}})))).to_string();
    assert!(h.contains("root=$proj") && !h.contains("settings.gradle") && h.contains("exec 'gradle' --console=plain"), "{h}");
    // buildProjectPath wins over projectPath.
    let h = helper_of(&launch(&cfg(json!({"projectPath": "web", "typeOptions": {"buildProjectPath": "api"}})))).to_string();
    assert!(h.contains("proj='/ws/api'"));
}

#[test]
fn maven_build_and_no_build() {
    let h = helper_of(&launch(&cfg(json!({"projectPath": "api", "typeOptions": {"buildTool": "maven", "mavenPath": "/opt/mvn"}})))).to_string();
    assert!(h.contains("(cd \"$proj\" && exec '/opt/mvn/bin/mvn' -pl . package -DskipTests); status=$?"), "{h}");
    let w = helper_of(&launch_on(&to(json!({"buildTool": "maven"})), Platform::Windows)).to_string();
    assert!(w.contains("& 'mvn.cmd' -pl . package -DskipTests"), "{w}");
    let none = helper_of(&launch(&to(json!({"buildTool": "none"})))).to_string();
    assert!(!none.contains("Building:") && !none.contains("gradlew") && !none.contains("mvn"), "{none}");
}

#[test]
fn reloadable_descriptor_only_when_reloadable() {
    let h = helper_of(&launch(&cfg(json!({})))).to_string();
    assert!(h.contains(&format!("reloadable='{}'", runtime::RELOADABLE_CONTEXT)));
    assert!(h.contains("descriptor=$CATALINA_BASE/conf/Catalina/localhost/$name.xml"));
    assert!(h.contains("descriptor=$target/META-INF/context.xml"));
    let off = helper_of(&launch(&to(json!({"reloadable": false})))).to_string();
    assert!(!off.contains("reloadable="));
}

#[test]
fn missing_home_or_artifact_does_not_launch() {
    let _h = MockHost::install();
    let c = ctx_for(Platform::Mac);
    assert!(Tomcat.launch(&to(json!({"tomcatHome": " "})), &c).err().unwrap().contains("tomcatHome"));
    assert!(Tomcat.launch(&to(json!({"artifactPath": ""})), &c).err().unwrap().contains("artifactPath"));
    assert!(Tomcat.launch(&to(json!({"buildTool": "ant"})), &c).is_err());
}

// ---- validate (TomcatTypeOptionsSchema) ----

#[test]
fn validation_rules() {
    let keys = |c: &RunConfig| Tomcat.validate(c).into_iter().map(|e| e.field_key).collect::<Vec<_>>();
    assert!(keys(&cfg(json!({}))).is_empty());
    let errs = Tomcat.validate(&to(json!({"tomcatHome": "", "artifactPath": " "})));
    assert_eq!(errs[0], FieldError { field_key: "typeOptions.tomcatHome".into(), message: "tomcatHome is required".into() });
    assert_eq!(errs[1].message, "artifactPath is required — pick a WAR or exploded directory");
    assert_eq!(keys(&to(json!({"httpPort": 0, "httpsPort": 70000, "ajpPort": 8009}))), ["typeOptions.httpPort", "typeOptions.httpsPort"]);
    assert_eq!(keys(&to(json!({"buildTool": "ant", "artifactKind": "ear", "gradleCommand": "gw"}))), ["typeOptions.buildTool", "typeOptions.gradleCommand", "typeOptions.artifactKind"]);
    assert_eq!(keys(&to(json!({"applicationContext": "/../x"}))), ["typeOptions.applicationContext"]);
}

// ---- watch_launch ----

#[test]
fn rebuild_on_save_watches_with_gradle() {
    let c = cfg(json!({"projectPath": "api", "typeOptions": {"rebuildOnSave": true, "buildRoot": "/ws", "jdkPath": "/opt/jdk"}}));
    let w = Tomcat.watch_launch(&c, &ctx_for(Platform::Mac)).expect("watcher");
    assert_eq!(w.program, Word::lit("./gradlew"));
    assert_eq!(w.args, ["-t", "--console=plain", ":api:classes", ":api:processResources"].map(Word::lit).to_vec());
    assert_eq!(w.cwd, Word::lit("/ws"));
    assert_eq!(w.path_prepend, vec![Word::lit("/opt/jdk/bin")]);
    let ctx = ctx_for(Platform::Mac);
    assert!(Tomcat.watch_launch(&to(json!({"rebuildOnSave": false})), &ctx).is_none());
    assert!(Tomcat.watch_launch(&to(json!({"rebuildOnSave": true, "buildTool": "maven"})), &ctx).is_none(), "Maven has no watch task");
    assert!(Tomcat.watch_launch(&to(json!({"rebuildOnSave": true, "buildTool": "none"})), &ctx).is_none());
}

#[test]
fn watcher_finds_the_gradle_root_like_the_build() {
    // Wrapper and no build root: the build walks up from the module, so the watcher must too.
    let c = cfg(json!({"projectPath": "api", "typeOptions": {"rebuildOnSave": true}}));
    for p in [Platform::Mac, Platform::Windows] {
        let _h = MockHost::install();
        let w = Tomcat.watch_launch(&c, &ctx_for(p)).expect("watcher");
        let (path, text) = &w.files[0];
        assert!(path.ends_with(&format!("rcm-x_tomcat-watch.{}", p.script_ext())), "{path}");
        let build = launch_on(&c, p);
        let walk = if p.is_windows() { "Test-Path -LiteralPath (Join-Path $d 'settings.gradle')" } else { "[ -e \"$d/settings.gradle\" ]" };
        assert!(text.contains(walk) && helper_of(&build).contains(walk), "{text}");
        if p.is_windows() {
            assert!(text.contains("Set-Location -LiteralPath $root") && text.contains("& '.\\gradlew.bat' -t --console=plain $classes $resources"), "{text}");
            assert_eq!((w.program.clone(), w.args.is_empty()), (Word::lit(path), true));
        } else {
            assert!(text.contains("cd \"$root\" || exit 1"), "{text}");
            assert_eq!((w.program.clone(), w.args.clone()), (Word::lit("sh"), vec![Word::lit(path)]));
        }
    }
    // System Gradle builds in the project itself: no walk-up, plain gradle_watch.
    let sys = cfg(json!({"projectPath": "api", "typeOptions": {"rebuildOnSave": true, "gradleCommand": "gradle"}}));
    let w = Tomcat.watch_launch(&sys, &ctx_for(Platform::Mac)).unwrap();
    assert!(w.files.is_empty());
    assert_eq!((w.cwd, w.program), (Word::lit("/ws/api"), Word::lit("gradle")));
}

#[test]
fn watcher_helper_really_runs_gradle_in_the_walked_up_root() {
    let sb = Sandbox::new("watch");
    sb.tomcat_and_project(0);
    let _h = MockHost::install();
    let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: sb.path("ws"), workspace_folder_name: "ws".into(), platform: Platform::Mac };
    let plugin = sb.path("plugin");
    std::fs::create_dir_all(&plugin).unwrap();
    let c = real(&sb, json!({"artifactPath": sb.path("ws/api/build/libs/api-2.war"), "rebuildOnSave": true}));
    let spec = watch_in(&c, &ctx, &plugin).expect("watcher");
    let path = sb.path("plugin/watch.sh");
    std::fs::write(&path, render_script(&spec, "w", Platform::Mac)).unwrap();
    let out = std::process::Command::new("/bin/sh").arg(&path).stdin(std::process::Stdio::null()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(sb.read("gradle.rec"), format!("args=-t --console=plain :api:classes :api:processResources\ncwd={}\n", sb.path("ws")));
}

// ---- a real-world configuration (anonymised) ----

fn demo() -> RunConfig {
    let file: Value = serde_json::from_str(include_str!("../../../tests/fixtures/tomcat/demo-run.json")).unwrap();
    RunConfig::from_value(file["configurations"][0].clone()).unwrap()
}

#[test]
fn demo_config_renders_a_sensible_script() {
    let _h = MockHost::install();
    let root = "/Users/u/git/demo";
    let ctx = LaunchCtx { ide_id: "rcm-0c8a5952-8fa6-4085-9237-1018f0708ee7".into(), root: root.into(), workspace_folder_name: "demo".into(), platform: Platform::Mac };
    let c = demo();
    assert!(Tomcat.validate(&c).is_empty(), "{:?}", Tomcat.validate(&c));
    let s = Tomcat.launch(&c, &ctx).unwrap();
    let base = format!("{}/tomcat-{}-rcm-0c8a5952-8fa6-4085-9237-1018f0708ee7", plugin_dir(), fnv1a64_hex(root));
    assert_eq!(env_of(&s, "CATALINA_HOME"), Some("'/Users/u/.rcm/tomcats/apache-tomcat-11.0.22'".into()));
    assert_eq!(env_of(&s, "JAVA_HOME"), Some("'/Users/u/.sdkman/candidates/java/current'".into()));
    assert_eq!(env_of(&s, "CATALINA_OPTS"), Some("'-Dliquibase.duplicateFileMode=WARN -Dspring.profiles.active=dev -Dspring.output.ansi.enabled=ALWAYS'".into()));
    assert_eq!(s.path_prepend, vec![Word::lit("/Users/u/.sdkman/candidates/java/current/bin")]);
    let xml = &s.files.iter().find(|(f, _)| *f == format!("{base}/conf/server.xml")).unwrap().1;
    assert!(xml.contains(r#"<Connector port="8181""#));
    let h = helper_of(&s);
    for part in [
        "proj='/Users/u/git/demo/api'",
        "root='/Users/u/git/demo'",
        "artifact='/Users/u/git/demo/api/build/libs/api-1.4.2.war'",
        "kind='war'",
        "name='ROOT'",
        "exec './gradlew' --console=plain \"$task\"",
        "exec \"${CATALINA_HOME%/}/bin/catalina.sh\" run",
    ] {
        assert!(h.contains(part), "{part}\n{h}");
    }
    let script = render_script(&s, c.name(), Platform::Mac);
    assert!(script.contains(&format!("cd '{base}' || exit 1")), "{script}");
    assert!(script.contains("export CATALINA_BASE="));
    assert!(script.trim_end().ends_with(&format!("exec 'sh' '{}/launch-{}-rcm-0c8a5952-8fa6-4085-9237-1018f0708ee7_tomcat.sh'", plugin_dir(), fnv1a64_hex(root))));
    // The secret of the config's env is not the adapter's business: no env entry of its own.
    assert!(env_of(&s, "API_TOKEN").is_none());
    // Windows renders too (same config, other platform).
    let wctx = LaunchCtx { platform: Platform::Windows, ..ctx };
    let w = Tomcat.launch(&c, &wctx).unwrap();
    assert!(helper_of(&w).contains("$root = '/Users/u/git/demo'"));
    assert!(Tomcat.watch_launch(&c, &wctx).is_none(), "rebuildOnSave is off");
}

// ---- the helper, for real ----

struct Sandbox {
    dir: std::path::PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let dir = std::env::temp_dir().join(format!("rcm-tomcat-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Sandbox { dir }
    }

    fn path(&self, rel: &str) -> String {
        self.dir.join(rel).to_string_lossy().into_owned()
    }

    fn write(&self, rel: &str, text: &str, exec: bool) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        if exec {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.dir.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    /// A Tomcat whose `catalina.sh` records its arguments, cwd and environment, and a Gradle
    /// project `ws` (module `api`) whose wrapper records its call and builds `api-2.war`.
    fn tomcat_and_project(&self, gradle_status: i32) {
        for f in ["server.xml", "web.xml", "context.xml", "tomcat-users.xml", "catalina.properties"] {
            self.write(&format!("tc/conf/{f}"), &format!("<{f}/>"), false);
        }
        let rec = self.path("catalina.rec");
        self.write(
            "tc/bin/catalina.sh",
            &format!("#!/bin/sh\n{{ echo \"args=$*\"; echo \"cwd=$(pwd)\"; echo \"base=$CATALINA_BASE\"; echo \"opts=$CATALINA_OPTS\"; }} > '{rec}'\n"),
            true,
        );
        self.write("ws/settings.gradle", "include 'api'\n", false);
        let grec = self.path("gradle.rec");
        let war = self.path("ws/api/build/libs/api-2.war");
        self.write(
            "ws/gradlew",
            &format!("#!/bin/sh\n{{ echo \"args=$*\"; echo \"cwd=$(pwd)\"; }} > '{grec}'\nmkdir -p \"$(dirname '{war}')\" && printf war2 > '{war}'\nexit {gradle_status}\n"),
            true,
        );
        self.write("ws/api/build.gradle", "plugins { id 'war' }\n", false);
    }

    /// Writes the launch script of `c` (files included) and runs it with `/bin/sh`.
    fn run(&self, c: &RunConfig) -> (std::process::Output, String) {
        let _h = MockHost::install();
        let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: self.path("ws"), workspace_folder_name: "ws".into(), platform: Platform::Mac };
        let plugin = self.path("plugin");
        std::fs::create_dir_all(&plugin).unwrap();
        let spec = launch_in(c, &ctx, &plugin).unwrap();
        let script = render_script(&spec, c.name(), Platform::Mac);
        let path = self.path("plugin/launch.sh");
        std::fs::write(&path, script).unwrap();
        let out = std::process::Command::new("/bin/sh").arg(&path).stdin(std::process::Stdio::null()).output().unwrap();
        (out, catalina_base(&plugin, &ctx))
    }
}

fn real(sb: &Sandbox, v: Value) -> RunConfig {
    let mut v = v;
    v["tomcatHome"] = json!(sb.path("tc/"));
    cfg(json!({"name": "Shop", "projectPath": "api", "typeOptions": v}))
}

#[test]
fn helper_really_builds_reselects_and_deploys_a_war() {
    let sb = Sandbox::new("war");
    sb.tomcat_and_project(0);
    // The configured WAR (api-1) is gone after the build: the newest one (api-2) is deployed.
    let c = real(&sb, json!({"artifactPath": sb.path("ws/api/build/libs/api-1.war"), "applicationContext": "/shop", "httpPort": 8181, "profiles": "dev"}));
    let (out, base) = sb.run(&c);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(sb.read("gradle.rec"), format!("args=--console=plain :api:war\ncwd={}\n", sb.path("ws")));
    assert!(stdout.contains("Configured artifact \"api-1.war\" no longer exists. Deploying newest build: \"api-2.war\"."), "{stdout}");
    let rec = sb.read("catalina.rec");
    assert!(rec.contains("args=run\n"), "{rec}");
    assert!(rec.contains(&format!("cwd={base}\n")) && rec.contains(&format!("base={base}\n")), "{rec}");
    assert!(rec.contains("opts=-Dspring.profiles.active=dev\n"), "{rec}");
    let rel = |p: &str| format!("{}/{p}", base.strip_prefix(&format!("{}/", sb.dir.to_string_lossy())).unwrap());
    assert_eq!(sb.read(&rel("webapps/shop.war")), "war2");
    assert_eq!(sb.read(&rel("conf/web.xml")), "<web.xml/>");
    assert_eq!(sb.read(&rel("conf/catalina.properties")), "<catalina.properties/>");
    assert!(sb.read(&rel("conf/server.xml")).contains("port=\"8181\""));
    assert_eq!(sb.read(&rel("conf/Catalina/localhost/shop.xml")), runtime::RELOADABLE_CONTEXT);
    for d in ["logs", "temp", "work"] {
        assert!(sb.dir.join(rel(d)).is_dir(), "{d}");
    }
    // A customised conf file survives the next run; the previous deployment is replaced.
    sb.write(&rel("conf/web.xml"), "mine", false);
    sb.write("ws/api/build/libs/api-1.war", "war1", false);
    let c = real(&sb, json!({"artifactPath": sb.path("ws/api/build/libs/api-1.war"), "applicationContext": "/shop", "buildTool": "none"}));
    let (out, _) = sb.run(&c);
    assert!(out.status.success());
    assert_eq!(sb.read(&rel("conf/web.xml")), "mine");
    assert_eq!(sb.read(&rel("webapps/shop.war")), "war1");
}

#[test]
fn helper_really_links_an_exploded_app() {
    let sb = Sandbox::new("exploded");
    sb.tomcat_and_project(0);
    sb.write("ws/api/build/exploded/app/WEB-INF/web.xml", "<web-app/>", false);
    let app = sb.path("ws/api/build/exploded/app");
    let c = real(&sb, json!({"artifactPath": app, "artifactKind": "exploded", "buildTool": "none"}));
    let (out, base) = sb.run(&c);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let link = std::path::Path::new(&base).join("webapps/ROOT");
    assert_eq!(std::fs::read_link(&link).unwrap().to_string_lossy(), app);
    assert_eq!(sb.read("ws/api/build/exploded/app/META-INF/context.xml"), runtime::RELOADABLE_CONTEXT);
    // Re-running replaces the link, never the linked build output.
    let (out, _) = sb.run(&c);
    assert!(out.status.success());
    assert_eq!(sb.read("ws/api/build/exploded/app/WEB-INF/web.xml"), "<web-app/>");
}

#[test]
fn helper_stops_when_the_build_fails() {
    let sb = Sandbox::new("fail");
    sb.tomcat_and_project(3);
    let c = real(&sb, json!({"artifactPath": sb.path("ws/api/build/libs/api-2.war")}));
    let (out, _) = sb.run(&c);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "Failed to prepare \"Shop\": ./gradlew exited with code 3");
    assert!(!sb.dir.join("catalina.rec").exists(), "Tomcat does not start after a failed build");
}

// ---- editor ----

#[test]
fn editor_validates_the_build_project_path() {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh"]);
    host.set_project_root(Some("/ws"));
    crate::util::platform::set_for_test(Platform::Mac);
    host.add_file("api/build.gradle", "plugins { id 'war' }");
    host.add_file("api/settings.gradle", "rootProject.name = 'api'");
    let mut s = crate::editor::EditorSession::new(crate::editor::Mode::Create, "tomcat", "/ws", "api");
    let msg = json!({"fieldKey": "typeOptions.buildProjectPath", "projectPath": "api", "buildTool": "either"});
    let actions = Tomcat.editor_actions().unwrap();
    assert_eq!(
        actions.on_message("validateProjectPath", &msg, &mut s).unwrap(),
        vec![json!({"cmd": "projectPathValidated", "fieldKey": "typeOptions.buildProjectPath", "ok": true})]
    );
    for other in ["detectPort", "recomputeClasspath", "loadTasks"] {
        assert_eq!(actions.on_message(other, &msg, &mut s), None, "{other}");
    }
}

#[test]
fn registered_for_tomcat() {
    let a = crate::adapters::adapter("tomcat").unwrap();
    assert_eq!((a.kind(), a.label()), ("tomcat", "Tomcat"));
    assert!(a.needs_folder_pick());
    assert!(a.editor_actions().is_some());
}

#[test]
fn debug_adds_the_agent_to_catalina_opts() {
    use crate::launch::DebugKind;
    let _h = MockHost::install();
    let c = cfg(json!({"typeOptions": {"vmOptions": "-Xmx1g"}}));
    let s = Tomcat.debug_launch(&c, &ctx_for(Platform::Mac)).unwrap().unwrap();
    assert_eq!(env_of(&s, "CATALINA_OPTS").unwrap(), "'-Xmx1g -agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:8000'");
    assert_eq!(Tomcat.debugger(&c), Some(DebugKind::Jvm { port: 8000 }));
    let bare = with_agent(LaunchSpec { env: vec![], ..launch(&c) }, "-a");
    assert_eq!(env_of(&bare, "CATALINA_OPTS").unwrap(), "'-a'");
}
