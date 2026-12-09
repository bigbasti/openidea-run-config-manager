//! Detection: the defaults, `findGoMains` on project files, `go.mod`, the Go toolchains (IDE SDKs
//! and the denied-`build.read` fallback of `detectGos.ts`), the streaming patches and the golden
//! context. The project folder `demo` lives in a project rooted at `/ws`.

use openidea_plugin::mock::MockHost;
use openidea_plugin::{ProcessOutput, SdkInfo};
use serde_json::{json, Value};

use super::*;
use crate::util::platform::{self, Platform};

const CAPS: [&str; 4] = ["project.read", "process:sh", "process:powershell", "build.read"];

fn host_on(p: Platform, caps: &[&str], files: &[(&str, &str)]) -> MockHost {
    let host = MockHost::install().with_capabilities(caps);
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

fn files_host(files: &[(&str, &str)]) -> MockHost {
    host_on(Platform::Mac, &CAPS, files)
}

fn fixture_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("demo/go.mod", include_str!("../../../tests/fixtures/go/demo/go.mod")),
        ("demo/main.go", include_str!("../../../tests/fixtures/go/demo/main.go")),
        ("demo/cmd/server/main.go", include_str!("../../../tests/fixtures/go/demo/cmd/server/main.go")),
        ("demo/internal/util/util.go", include_str!("../../../tests/fixtures/go/demo/internal/util/util.go")),
    ]
}

fn fixture_host() -> MockHost {
    files_host(&fixture_files())
}

fn run_slow(host: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    Go.detect_slow(&host.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

/// A shell that answers `go version` probes, `which`, `env` and symlink resolution.
fn shell(host: &MockHost, versions: &'static [(&'static str, &'static str)], answers: &'static [(&'static str, &'static str)]) {
    host.on_process("sh", move |args, _| {
        let script = args.last().unwrap().as_str();
        let ok = |out: &str| Ok(ProcessOutput { status: Some(0), stdout: out.to_string(), stderr: String::new() });
        let fail = || Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() });
        if let Some((_, out)) = versions.iter().find(|(bin, _)| script == format!("'{bin}' 'version'")) {
            return ok(out);
        }
        if let Some((_, out)) = answers.iter().find(|(q, _)| script == *q) {
            return ok(out);
        }
        if let Some(path) = script.strip_prefix("'readlink' '-f' ").map(|p| p.trim_matches('\'')) {
            return ok(&format!("{path}\n"));
        }
        fail()
    });
}

fn sdk(path: &str, home: Option<&str>, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo {
        kind: "go".into(),
        name: "go".into(),
        path: path.into(),
        version: version.map(String::from),
        source: "idea".into(),
        home: home.map(String::from),
        active,
    }
}

fn merged(host: &MockHost, folder: &str) -> Value {
    let mut ctx = Go.detect(&host.invocation().project().unwrap(), folder).context;
    for p in run_slow(host, folder) {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    ctx
}

fn installs(found: &[toolchains::GoInstall]) -> Vec<(&str, Option<&str>)> {
    found.iter().map(|g| (g.path.as_str(), g.version.as_deref())).collect()
}

// ---- detect ----

#[test]
fn detect_returns_the_run_defaults_and_an_empty_context() {
    let host = files_host(&[]);
    let d = Go.detect(&host.invocation().project().unwrap(), "nonexistent");
    assert_eq!(
        d.defaults,
        json!({"type": "go", "typeOptions": {"launchMode": "run", "goPath": "", "packagePath": "", "testArgs": "./...", "outputPath": "",
            "customArgs": "", "buildRoot": "", "race": false, "colorOutput": true}})
    );
    assert_eq!(d.context, json!({"gos": [], "mainPackages": [], "moduleName": ""}));
    assert_eq!(d.pending, ["typeOptions.buildRoot", "typeOptions.packagePath", "typeOptions.goPath"]);
}

// ---- findGoMains ----

#[test]
fn mains_are_package_directories_with_package_main_and_func_main() {
    let host = fixture_host();
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let mains = mains::find_go_mains(&fs, &fs.abs("demo"), &mut mains::ReadBudget::new());
    assert_eq!(mains, [".", "./cmd/server"]);
}

#[test]
fn mains_skip_tests_hidden_vendor_and_testdata_and_need_both_markers() {
    let main = "package main\n\nfunc main() {\n}\n";
    let host = files_host(&[
        ("app/run/main.go", main),
        ("app/run/main_test.go", main),
        ("app/.hidden/main.go", main),
        ("app/vendor/x/main.go", main),
        ("app/testdata/main.go", main),
        ("app/lib/lib.go", "package lib\n\nfunc main() {}\n"),
        ("app/nomain/x.go", "package main\n\nfunc other() {}\n"),
        ("app/spaced/s.go", "  package   main\n\nfunc  main ( ) {\n}\n"),
        ("app/mainx/m.go", "package mainx\nfunc main() {}\n"),
        ("app/notes.txt", main),
    ]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(mains::find_go_mains(&fs, &fs.abs("app"), &mut mains::ReadBudget::new()), ["./run", "./spaced"]);
}

#[test]
fn mains_look_four_directories_deep() {
    let main = "package main\nfunc main() {}\n";
    let host = files_host(&[("app/a/b/c/d/main.go", main), ("app/a/b/c/d/e/main.go", main)]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(mains::find_go_mains(&fs, &fs.abs("app"), &mut mains::ReadBudget::new()), ["./a/b/c/d"]);
}

#[test]
fn mains_scan_stops_at_the_read_budget() {
    let main = "package main\nfunc main() {}\n";
    let names: Vec<String> = (0..40).map(|i| format!("app/cmd{i:02}/main.go")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), main)).collect();
    let host = files_host(&files);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let mut budget = mains::ReadBudget(25);
    assert_eq!(mains::find_go_mains(&fs, &fs.abs("app"), &mut budget).len(), 25);
    assert_eq!(budget.0, 0);
    // The default budget is the TS `MAX_FILES`.
    assert_eq!(mains::ReadBudget::new().0, 500);
}

#[test]
fn module_name_is_the_module_directive() {
    assert_eq!(mains::module_name("// c\nmodule example.com/demo\n\ngo 1.22\n"), Some("example.com/demo".to_string()));
    assert_eq!(mains::module_name("go 1.22\n"), None);
    assert_eq!(mains::module_name("module   github.com/u/x // note\n"), Some("github.com/u/x".to_string()));
}

// ---- toolchains ----

#[test]
fn sdks_are_named_by_their_install_root_active_first() {
    let host = files_host(&[]);
    host.set_sdks(vec![
        sdk("/usr/local/go/bin/go", None, Some("go1.21.5"), false),
        sdk("/Users/u/sdk/go1.22.3/bin/go", Some("/Users/u/sdk/go1.22.3"), Some("1.22.3"), true),
        sdk("/opt/homebrew/opt/go/libexec", None, Some("Go 1.23.1"), false),
        sdk("/usr/local/go", None, None, false),
    ]);
    let project = host.invocation().project().unwrap();
    let found = toolchains::detect_gos(&project);
    assert_eq!(
        installs(&found),
        [("/Users/u/sdk/go1.22.3", Some("1.22.3")), ("/usr/local/go", Some("1.21.5")), ("/opt/homebrew/opt/go/libexec", Some("1.23.1"))]
    );
}

#[test]
fn windows_toolchains() {
    let host = host_on(Platform::Windows, &CAPS, &[]);
    host.set_sdks(vec![
        sdk("C:\\Program Files\\Go\\bin\\go.exe", None, Some("1.22.0"), true),
        sdk("C:\\Go", None, Some("1.20.1"), false),
        sdk("C:\\Users\\u\\scoop\\apps\\go\\current\\go.exe", None, None, false),
    ]);
    let found = toolchains::detect_gos(&host.invocation().project().unwrap());
    assert_eq!(
        installs(&found),
        [("C:\\Program Files\\Go", Some("1.22.0")), ("C:\\Go", Some("1.20.1")), ("C:\\Users\\u\\scoop\\apps\\go\\current", None)]
    );
    assert_eq!(toolchains::go_bin("C:\\Go\\", Platform::Windows), "C:\\Go\\bin\\go.exe");
    assert_eq!(toolchains::go_bin("/usr/local/go", Platform::Mac), "/usr/local/go/bin/go");
}

#[test]
fn without_build_read_goroot_path_version_managers_and_fixed_locations_are_probed() {
    let host = host_on(Platform::Mac, &["project.read", "process:sh"], &[]);
    shell(
        &host,
        &[],
        &[
            ("env", "HOME=/Users/u\nGOROOT=/Users/u/sdk/goroot\n"),
            ("command -v 'go'", "/usr/local/bin/go\n"),
            ("ls -1A -- '/Users/u/sdk/goroot/bin' 2>/dev/null", "go\ngofmt\n"),
            ("ls -1A -- '/Users/u/.gvm/gos' 2>/dev/null", "go1.21.5\nnotes.txt\n"),
            ("ls -1A -- '/Users/u/.gvm/gos/go1.21.5/bin' 2>/dev/null", "go\n"),
            ("ls -1A -- '/Users/u/.asdf/installs/go' 2>/dev/null", "1.22.3\n"),
            ("ls -1A -- '/Users/u/.asdf/installs/go/1.22.3/bin' 2>/dev/null", "go\n"),
            ("ls -1A -- '/usr/local/go/bin' 2>/dev/null", "go\n"),
            ("ls -1A -- '/opt/homebrew/opt/go/libexec/bin' 2>/dev/null", ""),
            // `go` on PATH is a symlink into the install root of /usr/local/go.
            ("'readlink' '-f' '/usr/local/bin/go'", "/usr/local/go/bin/go\n"),
        ],
    );
    let found = toolchains::detect_gos(&host.invocation().project().unwrap());
    assert_eq!(
        installs(&found),
        [
            ("/Users/u/sdk/goroot", None),
            ("/usr/local/go", None),
            ("/Users/u/.gvm/gos/go1.21.5", None),
            ("/Users/u/.asdf/installs/go/1.22.3", None),
        ]
    );
}

#[test]
fn windows_fallback_probes_the_fixed_locations() {
    let host = host_on(Platform::Windows, &["project.read", "process:powershell"], &[]);
    host.on_process("powershell", |args, _| {
        let script = args.last().unwrap().as_str();
        let out = match script {
            "Get-ChildItem env: | ForEach-Object { \"$($_.Name)=$($_.Value)\" }" => "USERPROFILE=C:\\Users\\u\nLOCALAPPDATA=C:\\Users\\u\\AppData\\Local\n",
            "(Get-Command 'go' -ErrorAction SilentlyContinue).Source" => "C:\\Program Files\\Go\\bin\\go.exe\n",
            "Get-ChildItem -Force -Name -LiteralPath 'C:\\Program Files\\Go\\bin' -ErrorAction SilentlyContinue" => "go.exe\ngofmt.exe\n",
            "Get-ChildItem -Force -Name -LiteralPath 'C:\\Users\\u\\AppData\\Local\\Programs\\go\\bin' -ErrorAction SilentlyContinue" => "go.exe\n",
            _ => "",
        };
        Ok(ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    let found = toolchains::detect_gos(&host.invocation().project().unwrap());
    assert_eq!(installs(&found), [("C:\\Program Files\\Go", None), ("C:\\Users\\u\\AppData\\Local\\Programs\\go", None)]);
}

#[test]
fn go_home_from_a_binary() {
    let h = |bin: &str, p: Platform| toolchains::go_home_from_bin(bin, p);
    assert_eq!(h("/usr/local/go/bin/go", Platform::Mac), Some("/usr/local/go".to_string()));
    assert_eq!(h("/usr/local/bin/go", Platform::Linux), Some("/usr/local".to_string()));
    assert_eq!(h("/opt/go/go", Platform::Mac), None);
    assert_eq!(h("C:\\Go\\bin\\go.exe", Platform::Windows), Some("C:\\Go".to_string()));
    assert_eq!(h("C:\\tools\\go.exe", Platform::Windows), Some("C:\\tools".to_string()));
}

#[test]
fn versions_are_parsed_from_go_version_output() {
    assert_eq!(toolchains::parse_go_version("go version go1.22.3 darwin/arm64"), Some("1.22.3".to_string()));
    assert_eq!(toolchains::parse_go_version("go version go1.21 linux/amd64"), Some("1.21".to_string()));
    assert_eq!(toolchains::parse_go_version("go version devel go1.23-abc"), None);
    assert_eq!(toolchains::parse_go_version(""), None);
}

#[test]
fn versions_are_probed_for_entries_without_one() {
    let host = files_host(&[]);
    shell(&host, &[("/opt/go-a/bin/go", "go version go1.20.4 linux/amd64\n")], &[]);
    let project = host.invocation().project().unwrap();
    let found = vec![
        toolchains::GoInstall { path: "/opt/go-a".into(), version: None },
        toolchains::GoInstall { path: "/opt/go-b".into(), version: Some("1.22.3".into()) },
        toolchains::GoInstall { path: "/opt/go-c".into(), version: None },
    ];
    let probed = toolchains::probe_versions(&project, &found);
    assert_eq!(installs(&probed), [("/opt/go-a", Some("1.20.4")), ("/opt/go-b", Some("1.22.3")), ("/opt/go-c", None)]);
    assert_eq!(host.process_runs().len(), 2, "the SDK's version is not probed");
}

#[test]
fn version_probes_stop_when_their_time_is_spent() {
    let host = files_host(&[]);
    // Each probe "takes" 15 s on the test clock: the second one exhausts the 20 s budget.
    crate::runs::state::set_now_for_test(1_000_000);
    host.on_process("sh", |_, _| {
        crate::runs::state::set_now_for_test(crate::runs::state::now_ms() + 15_000);
        Ok(ProcessOutput { status: Some(0), stdout: "go version go1.22.1 linux/amd64\n".into(), stderr: String::new() })
    });
    let project = host.invocation().project().unwrap();
    let found: Vec<toolchains::GoInstall> = ["/a", "/b", "/c", "/d"].iter().map(|p| toolchains::GoInstall { path: p.to_string(), version: None }).collect();
    let got: Vec<Option<String>> = toolchains::probe_versions(&project, &found).into_iter().map(|g| g.version).collect();
    assert_eq!(got, [Some("1.22.1".to_string()), Some("1.22.1".to_string()), None, None]);
    assert_eq!(host.process_runs().len(), 2);
}

// ---- the streaming patches ----

#[test]
fn slow_detection_emits_module_mains_options_toolchains_then_versions() {
    let host = fixture_host();
    host.set_sdks(vec![sdk("/Users/u/sdk/go1.22.3", None, None, true)]);
    shell(&host, &[("/Users/u/sdk/go1.22.3/bin/go", "go version go1.22.3 darwin/arm64\n")], &[]);
    let patches = run_slow(&host, "demo");
    assert_eq!(patches.len(), 6);
    // The module root spinner ends at once.
    assert_eq!(patches[0].context_patch, json!({}));
    assert_eq!(patches[0].resolved, ["typeOptions.buildRoot"]);
    assert_eq!(patches[1].context_patch, json!({"moduleName": "example.com/demo"}));
    // Two mains: nothing is picked for the user.
    assert_eq!(patches[2].context_patch, json!({"mainPackages": [".", "./cmd/server"]}));
    assert_eq!(patches[2].defaults_patch, None);
    assert_eq!(patches[2].resolved, ["typeOptions.packagePath"]);
    assert_eq!(
        patches[3].context_patch,
        json!({"mainPackageOptions": [{"value": ".", "label": "."}, {"value": "./cmd/server", "label": "./cmd/server"}]})
    );
    assert_eq!(patches[4].context_patch, json!({"gos": [{"path": "/Users/u/sdk/go1.22.3"}]}));
    assert_eq!(patches[4].defaults_patch, Some(json!({"typeOptions": {"goPath": "/Users/u/sdk/go1.22.3"}})));
    assert!(patches[4].resolved.is_empty());
    assert_eq!(patches[5].context_patch, json!({"gos": [{"path": "/Users/u/sdk/go1.22.3", "version": "1.22.3"}]}));
    assert_eq!(patches[5].resolved, ["typeOptions.goPath"]);
}

#[test]
fn a_single_main_package_becomes_the_default() {
    let host = files_host(&[("demo/go.mod", "module demo\n"), ("demo/cmd/app/main.go", "package main\nfunc main() {}\n")]);
    let patches = run_slow(&host, "demo");
    let mains = patches.iter().find(|p| p.context_patch.get("mainPackages").is_some()).unwrap();
    assert_eq!(mains.defaults_patch, Some(json!({"typeOptions": {"packagePath": "./cmd/app"}})));
}

#[test]
fn no_toolchains_end_the_spinner_without_probing_versions() {
    let host = files_host(&[("demo/go.mod", "module demo\n")]);
    host.set_sdks(vec![]);
    shell(&host, &[], &[("env", "HOME=/Users/u\n")]);
    let patches = run_slow(&host, "demo");
    let last = patches.last().unwrap();
    assert_eq!(last.context_patch, json!({}));
    assert_eq!(last.resolved, ["typeOptions.goPath"]);
    let gos = patches.iter().find(|p| p.context_patch.get("gos").is_some()).unwrap();
    assert_eq!(gos.context_patch, json!({"gos": []}));
    assert_eq!(gos.defaults_patch, None);
    assert!(host.process_runs().iter().all(|r| !r.args.last().unwrap().ends_with("'version'")));
}

#[test]
fn a_folder_without_go_mod_has_no_module_name() {
    let host = files_host(&[("demo/x.txt", "")]);
    let patches = run_slow(&host, "demo");
    assert!(patches.iter().all(|p| p.context_patch.get("moduleName").is_none()));
}

/// The editor's context after detection and every streaming patch.
#[test]
fn go_context_golden() {
    let host = fixture_host();
    host.set_sdks(vec![
        sdk("/Users/u/sdk/go1.22.3/bin/go", Some("/Users/u/sdk/go1.22.3"), Some("1.22.3"), true),
        sdk("/usr/local/go", None, None, false),
    ]);
    shell(&host, &[("/usr/local/go/bin/go", "go version go1.21.5 darwin/arm64\n")], &[]);
    let ctx = merged(&host, "demo");
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/go.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}
