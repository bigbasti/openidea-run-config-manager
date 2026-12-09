//! Ports of `test/buildActions.test.ts` plus the menu, script and terminal behaviour of the actions.

use openidea_plugin::mock::MockHost;
use serde_json::{json, Value};

use super::*;
use crate::caps;
use crate::launch::render_script;
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;

const ROOT: &str = "/ws";
const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Linux, Platform::Windows];

fn host() -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "events", "storage", "process:sh", "process:powershell"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    platform::set_for_test(Platform::Mac);
    let project = host.invocation().project().expect("project");
    (host, project)
}

fn base(kind: &str, to: Value) -> Value {
    json!({"id":"aaaaaaaa-1111-2222-3333-444444444444","name":"api","type":kind,"projectPath":"api","workspaceFolder":"ws","env":{},"programArgs":"","vmArgs":"","typeOptions":to})
}

fn cfg_of(v: Value) -> RunConfig {
    RunConfig::from_value(v).unwrap()
}

fn sb(tool: &str, over: Value) -> RunConfig {
    let mut to = json!({"launchMode":tool,"buildTool":tool,"gradleCommand":"./gradlew","profiles":"","mainClass":"","classpath":"","jdkPath":"","module":"","gradlePath":"","mavenPath":"","buildRoot":""});
    for (k, v) in over.as_object().unwrap() {
        to[k] = v.clone();
    }
    cfg_of(base("spring-boot", to))
}

fn npm(pm: &str) -> RunConfig {
    cfg_of(base("npm", json!({"scriptName":"start","packageManager":pm,"nodePath":""})))
}

fn python(path: &str) -> RunConfig {
    cfg_of(base("python", json!({"launchMode":"script","pythonPath":path,"scriptPath":"main.py"})))
}

fn go(path: &str) -> RunConfig {
    cfg_of(base("go", json!({"launchMode":"run","goPath":path,"packagePath":""})))
}

fn ids(c: &RunConfig, project: &Project) -> Vec<&'static str> {
    actions_for(c, project).iter().map(|a| a.id).collect()
}

fn spec_on(c: &RunConfig, action: &str, p: Platform) -> LaunchSpec {
    let root = if p.is_windows() { "C:\\ws" } else { ROOT };
    spec_for(c, action, root, p, Manifest::default()).unwrap()
}

fn lits(ws: &[&str]) -> Vec<Word> {
    ws.iter().map(|w| Word::lit(w)).collect()
}

// ---- context resolution (resolveBuildContext) ----

#[test]
fn types_without_a_build_tool_have_no_menu() {
    let (_h, project) = host();
    let custom = cfg_of(base("custom-command", json!({"command":"echo","cwd":"","shell":"default","interactive":false})));
    let docker = cfg_of(base("docker", json!({"containerId":"abc"})));
    let http = cfg_of(base("http-request", json!({})));
    for c in [custom, docker, http] {
        assert!(actions_for(&c, &project).is_empty(), "{}", c.kind());
    }
}

#[test]
fn maven_without_build_root_runs_in_the_project_without_module_prefix() {
    for p in PLATFORMS {
        let s = spec_on(&sb("maven", json!({})), "maven.clean", p);
        let root = if p.is_windows() { "C:\\ws\\api" } else { "/ws/api" };
        assert_eq!(s.cwd, Word::lit(root));
        assert_eq!(s.program, Word::lit(&p.tool("mvn")));
    }
}

#[test]
fn maven_path_is_used_for_the_binary() {
    let s = spec_on(&sb("maven", json!({"mavenPath":"/opt/maven/apache-maven-3.9.6/"})), "maven.test", Platform::Mac);
    assert_eq!(s.program, Word::lit("/opt/maven/apache-maven-3.9.6/bin/mvn"));
    let w = spec_on(&sb("maven", json!({"mavenPath":"C:\\maven\\"})), "maven.test", Platform::Windows);
    assert_eq!(w.program, Word::lit("C:\\maven\\bin\\mvn.cmd"));
}

#[test]
fn gradle_submodule_runs_in_the_build_root_with_a_module_prefix_and_the_wrapper() {
    let c = sb("gradle", json!({"buildRoot":"/ws"}));
    let s = spec_on(&c, "gradle.clean", Platform::Mac);
    assert_eq!(s.cwd, Word::lit("/ws"));
    assert_eq!(s.program, Word::lit("./gradlew"));
    assert_eq!(s.args, lits(&["--console=plain", ":api:clean"]));
    let w = spec_on(&sb("gradle", json!({"buildRoot":"C:\\ws"})), "gradle.clean", Platform::Windows);
    assert_eq!(w.program, Word::lit(".\\gradlew.bat"));
    assert_eq!(w.args, lits(&["--console=plain", ":api:clean"]));
}

#[test]
fn gradle_system_binary_with_gradle_path() {
    let c = sb("gradle", json!({"gradleCommand":"gradle","gradlePath":"/opt/gradle/gradle-8.5/"}));
    assert_eq!(spec_on(&c, "gradle.build", Platform::Mac).program, Word::lit("/opt/gradle/gradle-8.5/bin/gradle"));
}

#[test]
fn jdk_path_becomes_java_home_and_path() {
    let s = spec_on(&sb("maven", json!({"jdkPath":"/opt/jdk-21"})), "maven.build", Platform::Mac);
    assert_eq!(s.env, vec![("JAVA_HOME".to_string(), Word::lit("/opt/jdk-21"))]);
    assert_eq!(s.path_prepend, vec![Word::lit("/opt/jdk-21/bin")]);
}

fn tomcat(over: Value) -> RunConfig {
    let mut to = json!({"tomcatHome":"/opt/tc","jdkPath":"","httpPort":8080,"buildProjectPath":"api","buildRoot":"","buildTool":"none","gradleCommand":"./gradlew",
        "gradlePath":"","mavenPath":"","artifactPath":"","artifactKind":"war","applicationContext":"/","profiles":"","vmOptions":"","reloadable":true,"rebuildOnSave":false});
    for (k, v) in over.as_object().unwrap() {
        to[k] = v.clone();
    }
    let mut v = base("tomcat", to);
    v["projectPath"] = json!("");
    cfg_of(v)
}

#[test]
fn tomcat_without_build_tool_has_no_actions() {
    let (_h, project) = host();
    assert!(actions_for(&tomcat(json!({})), &project).is_empty());
}

#[test]
fn tomcat_builds_the_build_project_path() {
    let c = tomcat(json!({"buildTool":"gradle","buildRoot":"/ws"}));
    let s = spec_on(&c, "gradle.test", Platform::Mac);
    assert_eq!(s.cwd, Word::lit("/ws"));
    assert_eq!(s.args, lits(&["--console=plain", ":api:test"]));
    let m = spec_on(&tomcat(json!({"buildTool":"maven"})), "maven.test", Platform::Mac);
    assert_eq!(m.cwd, Word::lit("/ws/api"));
}

// ---- argv (buildCommandFor, npmCommandFor, pythonCommandFor, goCommandFor) ----

#[test]
fn maven_argv() {
    let c = sb("maven", json!({}));
    assert_eq!(spec_on(&c, "maven.clean", Platform::Mac).args, lits(&["clean"]));
    assert_eq!(spec_on(&c, "maven.build", Platform::Mac).args, lits(&["package", "-DskipTests"]));
    assert_eq!(spec_on(&c, "maven.test", Platform::Mac).args, lits(&["test"]));
}

#[test]
fn gradle_root_level_argv() {
    let c = sb("gradle", json!({}));
    assert_eq!(spec_on(&c, "gradle.clean", Platform::Mac).args, lits(&["--console=plain", "clean"]));
    assert_eq!(spec_on(&c, "gradle.build", Platform::Mac).args, lits(&["--console=plain", "assemble"]));
    assert_eq!(spec_on(&c, "gradle.test", Platform::Mac).args, lits(&["--console=plain", "test"]));
}

#[test]
fn gradle_submodule_argv_has_the_module_prefix() {
    let c = sb("gradle", json!({"buildRoot":"/ws"}));
    assert_eq!(spec_on(&c, "gradle.clean", Platform::Mac).args, lits(&["--console=plain", ":api:clean"]));
    assert_eq!(spec_on(&c, "gradle.build", Platform::Mac).args, lits(&["--console=plain", ":api:assemble"]));
    assert_eq!(spec_on(&c, "gradle.test", Platform::Mac).args, lits(&["--console=plain", ":api:test"]));
}

#[test]
fn npm_argv_and_package_managers() {
    for p in PLATFORMS {
        for pm in ["npm", "yarn", "pnpm"] {
            for a in ["install", "update", "prune"] {
                let s = spec_on(&npm(pm), &format!("npm.{a}"), p);
                assert_eq!(s.program, Word::lit(&p.tool(pm)));
                assert_eq!(s.args, lits(&[a]));
            }
        }
    }
    assert!(spec_for(&npm("bun"), "npm.install", ROOT, Platform::Mac, Manifest::default()).is_err());
}

#[test]
fn npm_uses_the_configured_node() {
    let c = cfg_of(base("npm", json!({"scriptName":"start","packageManager":"npm","nodePath":"/opt/node-20"})));
    assert_eq!(spec_on(&c, "npm.install", Platform::Mac).path_prepend, vec![Word::lit("/opt/node-20/bin")]);
}

fn manifest(py: bool, req: bool) -> Manifest {
    Manifest { pyproject: py, requirements: req }
}

#[test]
fn python_argv_per_manifest() {
    let c = python("/p/.venv");
    let s = |a: &str, m: Manifest| spec_for(&c, a, ROOT, Platform::Mac, m).unwrap().args;
    assert_eq!(s("python.installEditable", manifest(true, false)), lits(&["-m", "pip", "install", "-e", "."]));
    assert_eq!(s("python.installRequirements", manifest(false, true)), lits(&["-m", "pip", "install", "-r", "requirements.txt"]));
    assert_eq!(s("python.upgrade", manifest(true, false)), lits(&["-m", "pip", "install", "--upgrade", "-e", "."]));
    assert_eq!(s("python.upgrade", manifest(true, true)), lits(&["-m", "pip", "install", "--upgrade", "-e", "."]));
    assert_eq!(s("python.upgrade", manifest(false, true)), lits(&["-m", "pip", "install", "--upgrade", "-r", "requirements.txt"]));
    assert_eq!(s("python.freeze", manifest(false, false)), lits(&["-m", "pip", "freeze"]));
    assert_eq!(s("python.list", manifest(false, false)), lits(&["-m", "pip", "list"]));
}

#[test]
fn python_installs_need_their_manifest() {
    let c = python("");
    let e = spec_for(&c, "python.installRequirements", ROOT, Platform::Mac, manifest(true, false)).err().unwrap();
    assert!(e.contains("no requirements.txt at /ws/api") && e.contains("Install (editable)"), "{e}");
    let e = spec_for(&c, "python.installEditable", ROOT, Platform::Mac, manifest(false, true)).err().unwrap();
    assert!(e.contains("no pyproject.toml at /ws/api") && e.contains("Install requirements"), "{e}");
}

#[test]
fn python_interpreter_comes_from_python_path() {
    let m = manifest(true, true);
    assert_eq!(spec_for(&python(""), "python.list", ROOT, Platform::Mac, m).unwrap().program, Word::lit("python3"));
    assert_eq!(spec_for(&python("/opt/py"), "python.list", ROOT, Platform::Mac, m).unwrap().program, Word::lit("/opt/py/bin/python3"));
    assert_eq!(spec_for(&python("C:\\py"), "python.list", "C:\\ws", Platform::Windows, m).unwrap().program, Word::lit("C:\\py\\python.exe"));
}

#[test]
fn go_argv_binary_and_toolchain() {
    for (a, args) in [("go.modTidy", ["mod", "tidy"]), ("go.modDownload", ["mod", "download"]), ("go.build", ["build", "./..."]), ("go.test", ["test", "./..."])] {
        let s = spec_on(&go(""), a, Platform::Mac);
        assert_eq!((s.program, s.args), (Word::lit("go"), lits(&args)));
    }
    let s = spec_on(&go("/usr/local/go/"), "go.test", Platform::Mac);
    assert_eq!(s.program, Word::lit("/usr/local/go/bin/go"));
    assert_eq!(s.env, vec![("GOROOT".to_string(), Word::lit("/usr/local/go"))]);
    assert_eq!(s.path_prepend, vec![Word::lit("/usr/local/go/bin")]);
    assert_eq!(spec_on(&go("C:\\Go"), "go.test", Platform::Windows).program, Word::lit("C:\\Go\\bin\\go.exe"));
}

#[test]
fn unknown_actions_are_refused() {
    assert!(spec_for(&sb("maven", json!({})), "gradle.clean", ROOT, Platform::Mac, Manifest::default()).is_err());
    assert!(spec_for(&sb("maven", json!({})), "nope", ROOT, Platform::Mac, Manifest::default()).is_err());
}

// ---- the menu ----

#[test]
fn menu_entries_per_type() {
    let (_h, project) = host();
    let java = |tool: &str| cfg_of(base("java", json!({"launchMode":tool,"buildTool":tool,"gradleCommand":"./gradlew"})));
    let quarkus = |tool: &str| cfg_of(base("quarkus", json!({"launchMode":tool,"buildTool":tool,"gradleCommand":"./gradlew"})));
    let m = ["maven.clean", "maven.build", "maven.test"];
    let g = ["gradle.clean", "gradle.build", "gradle.test"];
    assert_eq!(ids(&sb("maven", json!({})), &project), m);
    assert_eq!(ids(&sb("gradle", json!({})), &project), g);
    assert_eq!(ids(&java("maven"), &project), m);
    assert_eq!(ids(&java("gradle"), &project), g);
    assert_eq!(ids(&quarkus("maven"), &project), m);
    assert_eq!(ids(&quarkus("gradle"), &project), g);
    assert_eq!(ids(&tomcat(json!({"buildTool":"maven"})), &project), m);
    assert_eq!(ids(&tomcat(json!({"buildTool":"gradle"})), &project), g);
    assert!(ids(&tomcat(json!({"buildTool":"none"})), &project).is_empty());
    // Like the TS code, only configurations with a `buildTool` option get Maven / Gradle entries.
    assert!(ids(&cfg_of(base("maven-goal", json!({"goal":"clean","jdkPath":"","mavenPath":"","buildRoot":""}))), &project).is_empty());
    assert!(ids(&cfg_of(base("gradle-task", json!({"task":"build","gradleCommand":"./gradlew"}))), &project).is_empty());
    assert!(ids(&cfg_of(base("java", json!({"launchMode":"java-main"}))), &project).is_empty(), "java without buildTool");
    assert_eq!(ids(&npm("pnpm"), &project), ["npm.install", "npm.update", "npm.prune"]);
    assert_eq!(ids(&python(""), &project), ["python.installEditable", "python.installRequirements", "python.upgrade", "python.freeze", "python.list"]);
    assert_eq!(ids(&go(""), &project), ["go.modTidy", "go.modDownload", "go.build", "go.test"]);
    for kind in ["custom-command", "docker", "http-request"] {
        assert!(ids(&cfg_of(base(kind, json!({}))), &project).is_empty(), "{kind}");
    }
}

#[test]
fn menu_labels_are_the_command_titles_of_the_extension() {
    let (_h, project) = host();
    let labels = |c: &RunConfig| actions_for(c, &project).iter().map(|a| a.label).collect::<Vec<_>>();
    assert_eq!(labels(&sb("maven", json!({}))), ["Maven: Clean", "Maven: Build (package -DskipTests)", "Maven: Test"]);
    assert_eq!(labels(&sb("gradle", json!({}))), ["Gradle: Clean", "Gradle: Build (assemble)", "Gradle: Test"]);
    assert_eq!(labels(&npm("npm")), ["npm: Install", "npm: Update", "npm: Prune"]);
    assert_eq!(
        labels(&python("")),
        ["pip: Install (editable)", "pip: Install requirements.txt", "pip: Upgrade dependencies", "pip: Freeze (lockfile snapshot)", "pip: List installed packages"]
    );
    assert_eq!(labels(&go("")), ["go mod tidy", "go mod download", "go build ./...", "go test ./..."]);
}

// ---- running ----

fn setup_with(c: Value) -> (MockHost, Project) {
    let (host, project) = host();
    host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":[c]}).to_string());
    (host, project)
}

fn script_of(id: &str) -> String {
    let path = crate::launch::scripts::script_path(ROOT, id, Platform::Mac).unwrap();
    openidea_plugin::host::fs::read_file(&path).unwrap()
}

const CFG_ID: &str = "aaaaaaaa-1111-2222-3333-444444444444";

#[test]
fn maven_build_uses_config_jdk() {
    let mut c = base("spring-boot", json!({"launchMode":"maven","buildTool":"maven","gradleCommand":"./gradlew","profiles":"","mainClass":"","classpath":"","jdkPath":"/opt/jdk-21","module":"","gradlePath":"","mavenPath":"/opt/maven","buildRoot":""}));
    c["name"] = json!("Shop API");
    let (_h, project) = setup_with(c);
    crate::util::calls::reset();
    run_action(CFG_ID, "maven.build", &project).unwrap();
    let file = format!("rcm-{CFG_ID}_action-maven-build");
    let script = script_of(&file);
    assert!(script.contains("export JAVA_HOME='/opt/jdk-21'"), "{script}");
    assert!(script.contains("export PATH='/opt/jdk-21/bin':\"$PATH\""), "{script}");
    assert!(script.contains("cd '/ws/api' || exit 1"), "{script}");
    assert!(script.trim_end().ends_with("exec '/opt/maven/bin/mvn' 'package' '-DskipTests'"), "{script}");
    let t = crate::util::calls::terminals();
    assert_eq!(t.len(), 1);
    let path = format!("{}/launch-{}-{file}.sh", openidea_plugin::host::fs::plugin_dir().unwrap(), fnv1a64_hex(ROOT));
    assert_eq!(t[0], (format!("action:rcm-{CFG_ID}:maven.build"), "Shop API \u{b7} Build".to_string(), "sh".to_string(), Platform::Mac.launcher_args(&path)));
    let _ = render_script;
    assert_eq!(crate::util::calls::count("run_command"), 0);
    assert_eq!(crate::util::calls::count("start"), 0);
}

#[test]
fn action_opens_terminal_once_per_key() {
    let (_h, project) = setup_with(base("npm", json!({"scriptName":"start","packageManager":"yarn","nodePath":""})));
    crate::util::calls::reset();
    run_action(CFG_ID, "npm.install", &project).unwrap();
    run_action(CFG_ID, "npm.install", &project).unwrap();
    let t = crate::util::calls::terminals();
    // The host answers the second request with the first session (focus), the key is the same.
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].0, t[1].0);
    assert_eq!(t[0].0, format!("action:rcm-{CFG_ID}:npm.install"));
    assert_eq!(t[0].1, "api \u{b7} yarn install");
    // A different action is its own session.
    run_action(CFG_ID, "npm.prune", &project).unwrap();
    assert_eq!(crate::util::calls::terminals()[2].0, format!("action:rcm-{CFG_ID}:npm.prune"));
}

#[test]
fn unknown_config_or_action_is_an_error() {
    let (_h, project) = setup_with(base("npm", json!({"scriptName":"start","packageManager":"npm","nodePath":""})));
    assert!(run_action("nope", "npm.install", &project).unwrap_err().contains("unknown configuration"));
    assert!(run_action(CFG_ID, "maven.clean", &project).unwrap_err().contains("not available"));
}

#[test]
fn env_files_outside_the_project_are_read_for_an_action() {
    let mut c = base("go", json!({"launchMode":"run","goPath":"","packagePath":""}));
    c["envFiles"] = json!(["../outside.env"]);
    c["env"] = json!({"B":"2"});
    let (host, project) = setup_with(c);
    host.on_process("sh", |_, _| Ok(openidea_plugin::ProcessOutput { status: Some(0), stdout: "A=1\n".into(), stderr: String::new() }));
    run_action(CFG_ID, "go.test", &project).unwrap();
    let script = script_of(&format!("rcm-{CFG_ID}_action-go-test"));
    assert!(script.contains("export A='1'") && script.contains("export B='2'"), "{script}");
}

#[test]
fn python_action_checks_the_manifest_of_the_project() {
    let (host, project) = setup_with(base("python", json!({"launchMode":"script","pythonPath":"","scriptPath":"main.py"})));
    host.add_file("api/requirements.txt", "flask\n");
    assert!(run_action(CFG_ID, "python.installEditable", &project).unwrap_err().contains("no pyproject.toml"));
    run_action(CFG_ID, "python.upgrade", &project).unwrap();
    let script = script_of(&format!("rcm-{CFG_ID}_action-python-upgrade"));
    assert!(script.trim_end().ends_with("exec 'python3' '-m' 'pip' 'install' '--upgrade' '-r' 'requirements.txt'"), "{script}");
}
