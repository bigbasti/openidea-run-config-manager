//! Detection: `PythonAdapter.detect.test.ts`, the scanners on project files, the interpreters
//! (IDE SDKs, virtual environments, the denied-`build.read` fallback), the streaming patches and the
//! golden context. The project folder `app` lives in a project rooted at `/ws`.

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
        ("app/pyproject.toml", include_str!("../../../tests/fixtures/python/app/pyproject.toml")),
        ("app/main.py", include_str!("../../../tests/fixtures/python/app/main.py")),
        ("app/tools/seed.py", include_str!("../../../tests/fixtures/python/app/tools/seed.py")),
        ("app/pkg/__main__.py", include_str!("../../../tests/fixtures/python/app/pkg/__main__.py")),
        ("app/pkg/__init__.py", ""),
        ("app/Procfile", include_str!("../../../tests/fixtures/python/app/Procfile")),
    ]
}

fn fixture_host() -> MockHost {
    files_host(&fixture_files())
}

fn run_slow(host: &MockHost, folder: &str) -> Vec<StreamingPatch> {
    let mut out = Vec::new();
    Python.detect_slow(&host.invocation().project().unwrap(), folder, &mut |p| out.push(p));
    out
}

/// A shell with no environment of interest that answers `python --version` probes.
fn shell(host: &MockHost, versions: &'static [(&'static str, &'static str)], which: &'static [(&'static str, &'static str)], env: &'static str) {
    host.on_process("sh", move |args, _| {
        let script = args.last().unwrap().as_str();
        let ok = |out: &str| Ok(ProcessOutput { status: Some(0), stdout: out.to_string(), stderr: String::new() });
        let fail = || Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() });
        if script == "env" {
            return ok(env);
        }
        if let Some((_, out)) = versions.iter().find(|(bin, _)| script == format!("'{bin}' '--version'")) {
            return ok(out);
        }
        if let Some((_, out)) = which.iter().find(|(name, _)| script == format!("command -v '{name}'")) {
            return ok(out);
        }
        if let Some(path) = script.strip_prefix("readlink -f ").map(|p| p.trim_matches('\'')) {
            return ok(&format!("{path}\n"));
        }
        fail()
    });
}

fn sdk(path: &str, home: Option<&str>, version: Option<&str>, active: bool) -> SdkInfo {
    SdkInfo {
        kind: "python".into(),
        name: "python".into(),
        path: path.into(),
        version: version.map(String::from),
        source: "idea".into(),
        home: home.map(String::from),
        active,
    }
}

fn merged(host: &MockHost, folder: &str) -> Value {
    let mut ctx = Python.detect(&host.invocation().project().unwrap(), folder).context;
    for p in run_slow(host, folder) {
        for (k, v) in p.context_patch.as_object().unwrap() {
            ctx[k] = v.clone();
        }
    }
    ctx
}

// ---- PythonAdapter.detect.test.ts ----

#[test]
fn detect_returns_the_script_defaults_and_an_empty_context() {
    let host = files_host(&[]);
    let d = Python.detect(&host.invocation().project().unwrap(), "nonexistent");
    assert_eq!(d.defaults["type"], "python");
    assert_eq!(d.defaults["typeOptions"]["launchMode"], "script");
    assert_eq!(
        d.defaults["typeOptions"],
        json!({"launchMode": "script", "pythonPath": "", "scriptPath": "", "moduleName": "", "framework": "", "frameworkCommand": "",
               "pytestArgs": "", "customArgs": "", "buildRoot": ""})
    );
    assert_eq!(d.context, json!({"pythons": [], "entryPoints": {"scripts": [], "modules": []}, "frameworks": []}));
    assert_eq!(d.pending, ["typeOptions.pythonPath"]);
}

// ---- the scanners on project files ----

#[test]
fn entry_points_are_scripts_with_a_main_guard_and_main_modules() {
    let host = fixture_host();
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let e = entry::find_entry_points(&fs, &fs.abs("app"), &mut entry::ReadBudget::new());
    assert_eq!(e.scripts, ["main.py", "tools/seed.py"]);
    assert_eq!(e.modules, ["pkg"]);
}

#[test]
fn entry_points_skip_environments_hidden_and_build_folders() {
    let guard = "if __name__ == \"__main__\":\n    pass\n";
    let host = files_host(&[
        ("app/run.py", guard),
        ("app/.venv/lib/site.py", guard),
        ("app/venv/x.py", guard),
        ("app/node_modules/y.py", guard),
        ("app/build/z.py", guard),
        ("app/.hidden.py", guard),
        ("app/.cache/w.py", guard),
        ("app/a/b/c/d/e/f/ok.py", guard),
        ("app/a/b/c/d/e/f/g/too_deep.py", guard),
        ("app/plain.py", "print(1)\n"),
    ]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(entry::find_entry_points(&fs, &fs.abs("app"), &mut entry::ReadBudget::new()).scripts, ["a/b/c/d/e/f/ok.py", "run.py"]);
}

#[test]
fn entry_points_are_capped_at_fifty() {
    let guard = "if __name__ == '__main__':\n    pass\n";
    let names: Vec<String> = (0..60).map(|i| format!("app/s{i:02}.py")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), guard)).collect();
    let host = files_host(&files);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(entry::find_entry_points(&fs, &fs.abs("app"), &mut entry::ReadBudget::new()).scripts.len(), 50);
}

#[test]
fn a_src_folder_is_the_module_prefix() {
    let host = files_host(&[("app/src/mypkg/__main__.py", ""), ("app/src/mypkg/__init__.py", ""), ("app/tools/__main__.py", "")]);
    host.add_dir("app/src");
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(entry::find_entry_points(&fs, &fs.abs("app"), &mut entry::ReadBudget::new()).modules, ["mypkg", "tools"]);
}

#[test]
fn asgi_apps_come_with_module_attribute_and_framework() {
    let host = fixture_host();
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let apps = entry::find_asgi_apps(&fs, &fs.abs("app"), &mut entry::ReadBudget::new());
    assert_eq!(apps, [entry::AsgiApp { module: "main".into(), attr: "app".into(), framework: "fastapi" }]);
    assert_eq!(apps[0].reference(), "main:app");
}

#[test]
fn asgi_apps_of_each_framework_and_package_layouts() {
    let host = files_host(&[
        ("app/src/web/server.py", "from flask import Flask\napplication = Flask(__name__)\n"),
        ("app/src/web/__init__.py", ""),
        ("app/api/__init__.py", "app = Starlette(debug=True)\n"),
        ("app/jobs.py", "celery_app = Celery('jobs',\n    broker='memory://')\n"),
        ("app/tests/test_x.py", "app = FastAPI()\n"),
        ("app/noapp.py", "x = 1\n# app = FastAPI()\n"),
    ]);
    host.add_dir("app/src");
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let got: Vec<(String, String, &str)> = entry::find_asgi_apps(&fs, &fs.abs("app"), &mut entry::ReadBudget::new()).into_iter().map(|a| (a.module, a.attr, a.framework)).collect();
    assert_eq!(
        got,
        [
            ("api".to_string(), "app".to_string(), "starlette"),
            ("jobs".to_string(), "celery_app".to_string(), "celery"),
            ("web.server".to_string(), "application".to_string(), "flask"),
        ]
    );
}

#[test]
fn django_project_is_the_manage_py() {
    let host = files_host(&[("app/manage.py", ""), ("other/src/manage.py", "")]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(entry::find_django_project(&fs, &fs.abs("app")).as_deref(), Some("manage.py"));
    assert_eq!(entry::find_django_project(&fs, &fs.abs("other")).as_deref(), Some("src/manage.py"));
    assert_eq!(entry::find_django_project(&fs, &fs.abs("none")), None);
}

#[test]
fn frameworks_come_from_the_dependency_files() {
    let host = fixture_host();
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let hits = frameworks::detect_frameworks(&fs, &fs.abs("app"));
    let got: Vec<(&str, &str)> = hits.iter().map(|h| (h.name, h.source.as_str())).collect();
    assert_eq!(got, [("fastapi", "pyproject.toml"), ("uvicorn", "pyproject.toml")]);
}

#[test]
fn frameworks_of_requirements_poetry_and_setup_cfg() {
    let host = files_host(&[
        ("a/requirements.txt", "Django==4.2\n"),
        ("a/requirements-dev.txt", "pytest\ncelery[redis]\n"),
        ("b/pyproject.toml", "[tool.poetry.dependencies]\npython = \"^3.11\"\nflask = \"^3.0\"\n"),
        ("c/setup.cfg", "[options]\ninstall_requires =\n    typer\n"),
    ]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let of = |d: &str| frameworks::detect_frameworks(&fs, &fs.abs(d)).into_iter().map(|h| (h.name, h.source)).collect::<Vec<_>>();
    assert_eq!(of("a"), [("django", "requirements.txt".to_string()), ("celery", "requirements-dev.txt".to_string())]);
    assert_eq!(of("b"), [("flask", "pyproject.toml".to_string())]);
    assert_eq!(of("c"), [("typer", "setup.cfg".to_string())]);
}

#[test]
fn frameworks_fall_back_to_top_level_imports() {
    let host = files_host(&[("app/app.py", "from flask import Flask\n"), ("app/sub/deep.py", "import django\n")]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let hits = frameworks::detect_frameworks(&fs, &fs.abs("app"));
    assert_eq!(hits, [frameworks::FrameworkHit { name: "flask", source: "app.py".into() }]);
}

#[test]
fn frameworks_look_in_parent_folders_up_to_the_repository_root() {
    let host = files_host(&[("requirements.txt", "flask\n"), ("svc/main.py", "x = 1\n")]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    // The project is the workspace root's child: the root's requirements.txt is one level up.
    let got: Vec<_> = frameworks::detect_frameworks(&fs, &fs.abs("svc")).into_iter().map(|h| (h.name, h.source)).collect();
    assert_eq!(got, [("flask", "../requirements.txt".to_string())]);
    // A .git folder is the boundary.
    let host = files_host(&[("requirements.txt", "flask\n"), ("svc/.git/HEAD", ""), ("svc/main.py", "x = 1\n")]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert!(frameworks::detect_frameworks(&fs, &fs.abs("svc")).is_empty());
}

#[test]
fn port_from_the_procfile_else_the_framework() {
    let host = fixture_host();
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(entry::detect_python_port(&fs, &fs.abs("app"), "flask"), Some(9000));
    let host = files_host(&[("app/Procfile", "worker: celery -A t worker\n")]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    assert_eq!(entry::detect_python_port(&fs, &fs.abs("app"), "flask"), Some(5000));
    assert_eq!(entry::detect_python_port(&fs, &fs.abs("app"), "celery"), None);
    assert_eq!(entry::detect_python_port(&fs, &fs.abs("none"), ""), None);
}

#[test]
fn framework_command_defaults_prefer_the_projects_own_app() {
    let app = |m: &str, a: &str, f: &'static str| entry::AsgiApp { module: m.into(), attr: a.into(), framework: f };
    let apps = [app("api.main", "app", "fastapi"), app("web", "application", "flask"), app("jobs", "c", "celery")];
    let pick = |fw: &str, mp: Option<&str>| pick_framework_command_default(fw, &apps, mp);
    assert_eq!(pick("fastapi", None), "api.main:app --reload");
    assert_eq!(pick("flask", None), "--app web run");
    assert_eq!(pick("celery", None), "-A jobs worker --loglevel=info");
    assert_eq!(pick("django", Some("manage.py")), "manage.py runserver");
    assert_eq!(pick("django", None), "runserver");
    assert_eq!(pick("starlette", None), "app:main");
    assert_eq!(pick("uvicorn", None), "app:main");
    assert_eq!(pick("typer", None), "");
    assert_eq!(pick("", None), "");
}

// ---- interpreters ----

#[test]
fn project_environments_come_first_and_the_ide_sdks_follow() {
    let host = files_host(&[("app/.venv/bin/python3", ""), ("app/venv/bin/python", ""), ("app/env/readme.txt", "")]);
    host.set_sdks(vec![
        sdk("/usr/bin/python3", None, Some("3.9.6"), false),
        sdk("/Users/u/.pyenv/versions/3.12.1/bin/python3", Some("/Users/u/.pyenv/versions/3.12.1"), Some("3.12.1"), true),
        sdk("/opt/homebrew/bin/python3.11", None, None, false),
        // The SDK of the project's own environment is one entry.
        sdk("/ws/app/.venv/bin/python3", Some("/ws/app/.venv"), Some("3.12.4"), false),
    ]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let found = interpreters::detect_pythons(&project, &fs, &fs.abs("app"));
    let got: Vec<(&str, Option<&str>)> = found.iter().map(|i| (i.path.as_str(), i.version.as_deref())).collect();
    assert_eq!(
        got,
        [
            ("/ws/app/.venv", Some("3.12.4")),
            ("/ws/app/venv", None),
            ("/Users/u/.pyenv/versions/3.12.1", Some("3.12.1")),
            ("/usr", Some("3.9.6")),
            ("/opt/homebrew/bin/python3.11", None),
        ]
    );
}

#[test]
fn windows_interpreters() {
    let host = host_on(Platform::Windows, &CAPS, &[("app/.venv/Scripts/python.exe", "")]);
    host.set_sdks(vec![
        sdk("C:\\Python312\\python.exe", None, Some("3.12.0"), true),
        sdk("C:\\work\\myenv\\Scripts\\python.exe", Some("C:\\work\\myenv"), None, false),
        sdk("C:\\Users\\u\\AppData\\Local\\Programs\\Python\\Python311", None, Some("Python 3.11.5"), false),
    ]);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let found = interpreters::detect_pythons(&project, &fs, &fs.abs("app"));
    let got: Vec<(&str, Option<&str>)> = found.iter().map(|i| (i.path.as_str(), i.version.as_deref())).collect();
    assert_eq!(
        got,
        [
            ("C:\\ws\\app\\.venv", None),
            ("C:\\Python312", Some("3.12.0")),
            // Not a conventionally named environment: named by its executable.
            ("C:\\work\\myenv\\Scripts\\python.exe", None),
            ("C:\\Users\\u\\AppData\\Local\\Programs\\Python\\Python311", Some("3.11.5")),
        ]
    );
    assert_eq!(interpreters::bin_path("C:\\ws\\app\\.venv", Platform::Windows), "C:\\ws\\app\\.venv\\Scripts\\python.exe");
}

#[test]
fn without_build_read_the_environment_and_path_are_probed() {
    let host = host_on(Platform::Mac, &["project.read", "process:sh"], &[("app/.venv/bin/python3", "")]);
    // The environment's interpreter exists; `python3` on PATH is a symlink into a Cellar.
    host.on_process("sh", |args, _| {
        let script = args.last().unwrap().as_str();
        let out = match script {
            "env" => "HOME=/Users/u\nVIRTUAL_ENV=/Users/u/envs/demo\n",
            "ls -1A -- '/Users/u/envs/demo/bin' 2>/dev/null" => "python3\n",
            "command -v 'python3'" => "/usr/local/bin/python3\n",
            s if s.starts_with("'readlink' '-f'") => "/usr/local/Cellar/python/3.12/bin/python3.12\n",
            _ => return Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() }),
        };
        Ok(ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let found = interpreters::detect_pythons(&project, &fs, &fs.abs("app"));
    let paths: Vec<&str> = found.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, ["/ws/app/.venv", "/Users/u/envs/demo", "/usr/local/Cellar/python/3.12/bin/python3.12"]);
}

#[test]
fn versions_are_probed_for_entries_without_one() {
    let host = files_host(&[("app/.venv/bin/python3", "")]);
    host.set_sdks(vec![sdk("/usr/bin/python3", None, Some("3.9.6"), true)]);
    shell(&host, &[("/ws/app/.venv/bin/python3", "Python 3.12.4\n")], &[], "HOME=/Users/u\n");
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    let found = interpreters::detect_pythons(&project, &fs, &fs.abs("app"));
    let probed = interpreters::probe_versions(&project, &found);
    let got: Vec<(&str, Option<&str>)> = probed.iter().map(|i| (i.path.as_str(), i.version.as_deref())).collect();
    assert_eq!(got, [("/ws/app/.venv", Some("3.12.4")), ("/usr", Some("3.9.6"))]);
    assert_eq!(host.process_runs().len(), 1, "the SDK's version is not probed");
}

// ---- the streaming patches ----

#[test]
fn slow_detection_emits_the_scan_then_interpreters_then_versions() {
    let host = fixture_host();
    add(&host, "app/.venv/bin/python3", "");
    host.set_sdks(vec![sdk("/usr/bin/python3", None, Some("3.9.6"), true)]);
    shell(&host, &[("/ws/app/.venv/bin/python3", "Python 3.12.4\n")], &[], "HOME=/Users/u\n");
    let patches = run_slow(&host, "app");
    assert_eq!(patches.len(), 3);
    // 1: entry points, frameworks, apps, port, with the framework defaults.
    assert_eq!(patches[0].context_patch["entryPoints"]["scripts"], json!([{"relativePath": "main.py"}, {"relativePath": "tools/seed.py"}]));
    assert_eq!(patches[0].context_patch["entryPoints"]["modules"], json!([{"dotted": "pkg"}]));
    assert_eq!(patches[0].context_patch["frameworks"], json!([{"name": "fastapi", "source": "pyproject.toml"}, {"name": "uvicorn", "source": "pyproject.toml"}]));
    assert_eq!(patches[0].context_patch["asgiApps"], json!([{"module": "main", "attr": "app", "ref": "main:app", "framework": "fastapi"}]));
    assert_eq!(patches[0].context_patch["djangoProject"], Value::Null);
    assert_eq!(patches[0].context_patch["detectedPort"], 9000);
    assert_eq!(patches[0].defaults_patch, Some(json!({"port": 9000, "typeOptions": {"framework": "fastapi", "frameworkCommand": "main:app --reload"}})));
    assert!(patches[0].resolved.is_empty());
    // 2: interpreters (paths), the first is the default.
    assert_eq!(patches[1].context_patch, json!({"pythons": [{"path": "/ws/app/.venv"}, {"path": "/usr"}]}));
    assert_eq!(patches[1].defaults_patch, Some(json!({"typeOptions": {"pythonPath": "/ws/app/.venv"}})));
    assert!(patches[1].resolved.is_empty());
    // 3: versions, and the spinner of the field ends.
    assert_eq!(patches[2].context_patch, json!({"pythons": [{"path": "/ws/app/.venv", "version": "3.12.4"}, {"path": "/usr", "version": "3.9.6"}]}));
    assert_eq!(patches[2].resolved, ["typeOptions.pythonPath"]);
}

#[test]
fn a_django_project_defaults_to_manage_py() {
    let host = files_host(&[("app/manage.py", "import django\n"), ("app/requirements.txt", "django\n")]);
    let patches = run_slow(&host, "app");
    assert_eq!(patches[0].context_patch["djangoProject"], json!({"managePy": "manage.py"}));
    assert_eq!(patches[0].defaults_patch, Some(json!({"port": 8000, "typeOptions": {"framework": "django", "frameworkCommand": "manage.py runserver"}})));
}

#[test]
fn a_project_without_frameworks_patches_no_defaults() {
    let host = files_host(&[("app/x.py", "print(1)\n")]);
    let patches = run_slow(&host, "app");
    assert_eq!(patches[0].defaults_patch, None);
    assert!(patches[0].context_patch.get("detectedPort").is_none());
}

#[test]
fn no_interpreters_end_the_spinner_without_probing_versions() {
    let host = files_host(&[("app/x.py", "print(1)\n")]);
    shell(&host, &[], &[], "HOME=/Users/u\n");
    let patches = run_slow(&host, "app");
    assert_eq!(patches.len(), 3);
    assert_eq!(patches[1].context_patch, json!({"pythons": []}));
    assert_eq!(patches[1].defaults_patch, None);
    assert_eq!(patches[2].context_patch, json!({}));
    assert_eq!(patches[2].resolved, ["typeOptions.pythonPath"]);
}

/// The editor's context after detection and every streaming patch.
#[test]
fn python_context_golden() {
    let host = fixture_host();
    add(&host, "app/.venv/bin/python3", "");
    host.set_sdks(vec![
        sdk("/Users/u/.pyenv/versions/3.12.1/bin/python3", Some("/Users/u/.pyenv/versions/3.12.1"), Some("3.12.1"), true),
        sdk("/usr/bin/python3", None, Some("3.9.6"), false),
    ]);
    shell(&host, &[("/ws/app/.venv/bin/python3", "Python 3.12.1\n")], &[], "HOME=/Users/u\n");
    let ctx = merged(&host, "app");
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/python.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}

#[test]
fn the_scans_share_one_read_budget() {
    let guard = "if __name__ == '__main__':\n    pass\n";
    let names: Vec<String> = (0..40).map(|i| format!("app/s{i:02}.py")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), guard)).collect();
    let host = files_host(&files);
    let project = host.invocation().project().unwrap();
    let fs = Fs::new(&project);
    // Fewer reads than files: the scripts stop at the budget.
    let mut budget = entry::ReadBudget(25);
    assert_eq!(entry::find_entry_points(&fs, &fs.abs("app"), &mut budget).scripts.len(), 25);
    assert_eq!(budget.0, 0);
    // The app scan gets nothing from an empty budget.
    host.add_file("app/zz_app.py", "app = FastAPI()\n");
    assert!(entry::find_asgi_apps(&fs, &fs.abs("app"), &mut budget).is_empty());
    assert_eq!(entry::find_asgi_apps(&fs, &fs.abs("app"), &mut entry::ReadBudget::new()).len(), 1);
    // The default budget is the documented cap.
    assert_eq!(entry::ReadBudget::new().0, entry::MAX_READS);
}

#[test]
fn version_probes_stop_when_their_time_is_spent() {
    let host = files_host(&[]);
    // Each probe "takes" 15 s on the test clock: the second one exhausts the 20 s budget.
    crate::runs::state::set_now_for_test(1_000_000);
    host.on_process("sh", |_, _| {
        crate::runs::state::set_now_for_test(crate::runs::state::now_ms() + 15_000);
        Ok(ProcessOutput { status: Some(0), stdout: "Python 3.11.2\n".into(), stderr: String::new() })
    });
    let project = host.invocation().project().unwrap();
    let found: Vec<interpreters::Interp> = ["/a", "/b", "/c", "/d"].iter().map(|p| interpreters::Interp { path: p.to_string(), version: None }).collect();
    let got: Vec<Option<String>> = interpreters::probe_versions(&project, &found).into_iter().map(|i| i.version).collect();
    assert_eq!(got, [Some("3.11.2".to_string()), Some("3.11.2".to_string()), None, None]);
    assert_eq!(host.process_runs().len(), 2);
}
