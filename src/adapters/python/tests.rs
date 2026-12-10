//! Launch and validation. Ports of `test/buildPythonCommand.test.ts` and the `buildCommand` cases
//! of `test/PythonAdapter.build.test.ts` (debugging is not ported), run for every platform.

use serde_json::{json, Value};

use super::*;
use crate::launch::render_script;
use crate::util::platform::Platform;
use crate::util::shell::Seg;

const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Linux, Platform::Windows];

/// `cfg` of `buildPythonCommand.test.ts`.
fn cfg_with(type_options: Value, extra: Value) -> RunConfig {
    let mut to = json!({
        "launchMode": "script", "pythonPath": "/opt/py-3.12", "scriptPath": "main.py", "moduleName": "",
        "framework": "", "frameworkCommand": "", "pytestArgs": "", "customArgs": "", "buildRoot": ""
    });
    for (k, v) in type_options.as_object().unwrap() {
        to[k] = v.clone();
    }
    let mut c = json!({
        "id": "bbbbbbbb-1111-2222-3333-444444444444", "name": "x", "type": "python",
        "projectPath": "api", "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to
    });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    RunConfig::from_value(c).unwrap()
}

fn cfg(type_options: Value) -> RunConfig {
    cfg_with(type_options, json!({}))
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch(c: &RunConfig, p: Platform) -> LaunchSpec {
    Python.launch(c, &ctx_for(p)).unwrap()
}

fn lits(ws: &[&str]) -> Vec<Word> {
    ws.iter().map(|w| Word::lit(w)).collect()
}

fn args_of_mode(mode_options: Value) -> Vec<Word> {
    launch(&cfg(mode_options), Platform::Mac).args
}

// ---- buildPythonCommand.test.ts ----

#[test]
fn script_mode() {
    for p in PLATFORMS {
        let s = launch(&cfg(json!({"launchMode": "script", "scriptPath": "app.py"})), p);
        assert_eq!(s.args, lits(&["app.py"]));
    }
}

#[test]
fn script_mode_with_program_args() {
    for p in PLATFORMS {
        let s = launch(&cfg_with(json!({"scriptPath": "app.py"}), json!({"programArgs": "--port 9000 --debug"})), p);
        assert_eq!(s.args, lits(&["app.py", "--port", "9000", "--debug"]));
    }
}

#[test]
fn module_mode() {
    assert_eq!(args_of_mode(json!({"launchMode": "module", "moduleName": "mypkg.cli"})), lits(&["-m", "mypkg.cli"]));
}

#[test]
fn framework_django() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "django", "frameworkCommand": "runserver"})),
        lits(&["-m", "django", "runserver"])
    );
}

#[test]
fn framework_uvicorn() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "uvicorn", "frameworkCommand": "app:main --reload"})),
        lits(&["-m", "uvicorn", "app:main", "--reload"])
    );
}

#[test]
fn framework_gunicorn() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "gunicorn", "frameworkCommand": "app:app -b 0.0.0.0:8000"})),
        lits(&["-m", "gunicorn", "app:app", "-b", "0.0.0.0:8000"])
    );
}

#[test]
fn framework_fastapi_and_starlette_route_through_uvicorn() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "fastapi", "frameworkCommand": "app:main --reload"})),
        lits(&["-m", "uvicorn", "app:main", "--reload"])
    );
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "starlette", "frameworkCommand": "app:main"})),
        lits(&["-m", "uvicorn", "app:main"])
    );
}

#[test]
fn framework_flask_and_celery() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "flask", "frameworkCommand": "--app api.main run --debug"})),
        lits(&["-m", "flask", "--app", "api.main", "run", "--debug"])
    );
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "celery", "frameworkCommand": "-A tasks worker --loglevel=info"})),
        lits(&["-m", "celery", "-A", "tasks", "worker", "--loglevel=info"])
    );
}

#[test]
fn framework_typer_passes_the_command_through() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "typer", "frameworkCommand": "cli.py run"})),
        lits(&["cli.py", "run"])
    );
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "click", "frameworkCommand": "-m tool go"})),
        lits(&["-m", "tool", "go"])
    );
}

#[test]
fn framework_script_commands_run_the_script() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "django", "frameworkCommand": "manage.py runserver 0.0.0.0:8000"})),
        lits(&["manage.py", "runserver", "0.0.0.0:8000"])
    );
}

#[test]
fn unknown_framework_name_is_the_module() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "framework", "framework": "hypercorn", "frameworkCommand": "app:app"})),
        lits(&["-m", "hypercorn", "app:app"])
    );
}

#[test]
fn framework_mode_without_a_framework_does_not_launch() {
    let e = Python
        .launch(&cfg(json!({"launchMode": "framework", "framework": "", "frameworkCommand": "app:main --reload"})), &ctx_for(Platform::Mac))
        .err()
        .unwrap();
    assert!(e.contains("no framework picked"), "{e}");
}

#[test]
fn pytest_mode_ignores_program_args() {
    for p in PLATFORMS {
        let c = cfg_with(json!({"launchMode": "pytest", "pytestArgs": "tests/foo.py -k smoke"}), json!({"programArgs": "--ignored"}));
        assert_eq!(launch(&c, p).args, lits(&["-m", "pytest", "tests/foo.py", "-k", "smoke"]));
    }
}

#[test]
fn custom_mode_splits_quotes() {
    assert_eq!(args_of_mode(json!({"launchMode": "custom", "customArgs": "-c \"print(1)\""})), lits(&["-c", "print(1)"]));
}

#[test]
fn interpreter_args_come_before_the_script() {
    for p in PLATFORMS {
        let s = launch(&cfg_with(json!({"scriptPath": "app.py"}), json!({"vmArgs": "-O -W default"})), p);
        assert_eq!(s.args, lits(&["-O", "-W", "default", "app.py"]));
    }
    let s = launch(&cfg_with(json!({"launchMode": "module", "moduleName": "m"}), json!({"vmArgs": "-X faulthandler", "programArgs": "--x"})), Platform::Mac);
    assert_eq!(s.args, lits(&["-X", "faulthandler", "-m", "m", "--x"]));
}

// ---- the interpreter (`pythonBin`) ----

#[test]
fn interpreter_of_a_home_per_platform() {
    for p in [Platform::Mac, Platform::Linux] {
        assert_eq!(launch(&cfg(json!({})), p).program, Word::lit("/opt/py-3.12/bin/python3"));
    }
    let s = launch(&cfg(json!({"pythonPath": "C:\\Python312"})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\Python312\\python.exe"));
}

#[test]
fn trailing_separators_of_the_home_are_ignored() {
    assert_eq!(launch(&cfg(json!({"pythonPath": "/opt/py/"})), Platform::Mac).program, Word::lit("/opt/py/bin/python3"));
    assert_eq!(launch(&cfg(json!({"pythonPath": "C:\\Python312\\"})), Platform::Windows).program, Word::lit("C:\\Python312\\python.exe"));
}

#[test]
fn virtual_environments_use_their_scripts_folder_on_windows() {
    for name in [".venv", "venv", "env"] {
        let s = launch(&cfg(json!({"pythonPath": format!("C:\\ws\\api\\{name}")})), Platform::Windows);
        assert_eq!(s.program, Word::lit(&format!("C:\\ws\\api\\{name}\\Scripts\\python.exe")));
        let s = launch(&cfg(json!({"pythonPath": format!("/ws/api/{name}")})), Platform::Mac);
        assert_eq!(s.program, Word::lit(&format!("/ws/api/{name}/bin/python3")));
    }
}

#[test]
fn an_executable_is_launched_as_it_is() {
    let s = launch(&cfg(json!({"pythonPath": "/opt/homebrew/bin/python3.12"})), Platform::Mac);
    assert_eq!(s.program, Word::lit("/opt/homebrew/bin/python3.12"));
    let s = launch(&cfg(json!({"pythonPath": "C:\\work\\myenv\\Scripts\\python.exe"})), Platform::Windows);
    assert_eq!(s.program, Word::lit("C:\\work\\myenv\\Scripts\\python.exe"));
}

#[test]
fn blank_python_path_uses_the_path_lookup() {
    for p in [Platform::Mac, Platform::Linux] {
        assert_eq!(launch(&cfg(json!({"pythonPath": ""})), p).program, Word::lit("python3"));
    }
    assert_eq!(launch(&cfg(json!({"pythonPath": "  "})), Platform::Mac).program, Word::lit("python3"));
    assert_eq!(launch(&cfg(json!({"pythonPath": ""})), Platform::Windows).program, Word::lit("python.exe"));
}

#[test]
fn home_and_variables_in_python_path() {
    let s = launch(&cfg(json!({"pythonPath": "~/.pyenv/versions/3.12.1"})), Platform::Mac);
    assert_eq!(s.program, Word(vec![Seg::Env("HOME".into()), Seg::Lit("/.pyenv/versions/3.12.1/bin/python3".into())]));
    let s = launch(&cfg(json!({"pythonPath": "~\\Python312"})), Platform::Windows);
    assert_eq!(s.program, Word(vec![Seg::Env("USERPROFILE".into()), Seg::Lit("\\Python312\\python.exe".into())]));
    let s = launch(&cfg(json!({"pythonPath": "${workspaceFolder}/api/.venv"})), Platform::Mac);
    assert_eq!(s.program, Word::lit("/ws/api/.venv/bin/python3"));
}

// ---- the rest of the launch ----

#[test]
fn variables_resolve_per_argument() {
    let c = cfg_with(json!({"scriptPath": "${workspaceFolder}/run.py"}), json!({"programArgs": "--token ${env:TOKEN} \"a b\""}));
    let s = launch(&c, Platform::Mac);
    assert_eq!(s.args, vec![Word::lit("/ws/run.py"), Word::lit("--token"), Word(vec![Seg::Env("TOKEN".into())]), Word::lit("a b")]);
}

#[test]
fn cwd_is_the_project_directory_and_nothing_else_is_set() {
    for p in PLATFORMS {
        let s = launch(&cfg(json!({})), p);
        assert_eq!(s.cwd, Word::lit(&p.join(&ctx_for(p).root, "api")));
        assert!(s.env.is_empty() && s.path_prepend.is_empty() && s.files.is_empty() && s.on_exit.is_none());
    }
}

#[test]
fn rendered_script_runs_the_interpreter_in_the_project() {
    let s = launch(&cfg_with(json!({"scriptPath": "my app.py"}), json!({})), Platform::Mac);
    let script = render_script(&s, "x", Platform::Mac);
    assert!(script.contains("cd '/ws/api' || exit 1"), "{script}");
    assert!(script.contains("exec '/opt/py-3.12/bin/python3' 'my app.py'"), "{script}");
    let s = launch(&cfg(json!({"pythonPath": "C:\\Python312"})), Platform::Windows);
    let script = render_script(&s, "x", Platform::Windows);
    assert!(script.contains("& 'C:\\Python312\\python.exe' 'main.py'"), "{script}");
}

#[test]
fn script_and_module_modes_need_a_target() {
    assert!(Python.launch(&cfg(json!({"scriptPath": " "})), &ctx_for(Platform::Mac)).is_err());
    assert!(Python.launch(&cfg(json!({"launchMode": "module", "moduleName": ""})), &ctx_for(Platform::Mac)).is_err());
}

#[test]
fn an_unknown_launch_mode_does_not_launch() {
    assert!(Python.launch(&cfg(json!({"launchMode": "debug"})), &ctx_for(Platform::Mac)).is_err());
}

// ---- validate ----

#[test]
fn valid_configurations_have_no_errors() {
    assert!(Python.validate(&cfg(json!({}))).is_empty());
    for mode in LAUNCH_MODES {
        assert!(Python.validate(&cfg(json!({"launchMode": mode}))).is_empty(), "{mode}");
    }
    for fw in frameworks::framework_names() {
        assert!(Python.validate(&cfg(json!({"framework": fw}))).is_empty(), "{fw}");
    }
}

#[test]
fn launch_mode_and_framework_are_enums() {
    let errs = Python.validate(&cfg(json!({"launchMode": "debug", "framework": "tornado"})));
    let keys: Vec<&str> = errs.iter().map(|e| e.field_key.as_str()).collect();
    assert_eq!(keys, ["typeOptions.launchMode", "typeOptions.framework"]);
    assert_eq!(Python.validate(&cfg(json!({"launchMode": ""}))).len(), 1);
}

#[test]
fn registered_for_python() {
    let a = crate::adapters::adapter("python").unwrap();
    assert_eq!((a.kind(), a.label()), ("python", "Python"));
    assert!(a.needs_folder_pick());
    assert!(a.editor_actions().is_some());
    assert!(a.watch_launch(&cfg(json!({})), &ctx_for(Platform::Mac)).is_none());
}

#[test]
fn debug_runs_debugpy_after_the_interpreter_flags() {
    use crate::launch::DebugKind;
    let c = cfg_with(json!({"debugPort": 5679}), json!({"vmArgs": "-X dev", "programArgs": "--a"}));
    let s = Python.debug_launch(&c, &ctx_for(Platform::Mac)).unwrap().unwrap();
    assert_eq!(s.args, lits(&["-X", "dev", "-m", "debugpy", "--listen", "127.0.0.1:5679", "main.py", "--a"]));
    assert_eq!(Python.debugger(&c), Some(DebugKind::Python { port: 5679 }));
}
