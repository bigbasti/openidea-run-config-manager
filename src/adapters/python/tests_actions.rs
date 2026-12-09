//! The `createVenv` and `pipInstall` messages: the command each runs per platform, the outcome the
//! dialog gets, and what happens on failure, timeout and cancel.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{NotificationLevel, ProcessOutput};
use serde_json::{json, Value};

use super::actions::{failed, Failure};
use super::*;
use crate::editor::{EditorSession, Mode};
use crate::util::platform::{self, Platform};

fn host_on(p: Platform) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "process:powershell", "build.read"]);
    host.set_project_root(Some(if p.is_windows() { "C:\\ws" } else { "/ws" }));
    platform::set_for_test(p);
    crate::util::calls::reset();
    host
}

fn session(p: Platform) -> EditorSession {
    let mut s = EditorSession::new(Mode::Create, "python", if p.is_windows() { "C:\\ws" } else { "/ws" }, "api");
    s.context = json!({"pythons": [{"path": "/usr", "version": "3.9.6"}], "frameworks": []});
    s
}

fn act(cmd: &str, msg: Value, s: &mut EditorSession) -> Option<Vec<Value>> {
    Python.editor_actions().unwrap().on_message(cmd, &msg, s)
}

/// Answers every script of the platform shell with `status`/`stdout`/`stderr` and records the scripts.
fn answering(h: &MockHost, p: Platform, status: i32, stdout: &str, stderr: &str) -> Rc<RefCell<Vec<String>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (s, out, err) = (seen.clone(), stdout.to_string(), stderr.to_string());
    h.on_process(p.shell_program(), move |args, _| {
        s.borrow_mut().push(args.last().unwrap().clone());
        Ok(ProcessOutput { status: Some(status), stdout: out.clone(), stderr: err.clone() })
    });
    seen
}

fn kinds(replies: &[Value]) -> Vec<&str> {
    replies.iter().map(|r| r["cmd"].as_str().unwrap()).collect()
}

fn notes(h: &MockHost, level: NotificationLevel) -> Vec<String> {
    h.notifications().into_iter().filter(|n| n.level == level).map(|n| n.body).collect()
}

// ---- createVenv ----

#[test]
fn create_venv_runs_python_m_venv_in_the_project_folder() {
    let h = host_on(Platform::Mac);
    let seen = answering(&h, Platform::Mac, 0, "Python 3.12.1\n", "");
    let mut s = session(Platform::Mac);
    let r = act("createVenv", json!({"pythonPath": "/Users/u/.pyenv/versions/3.12.1", "projectPath": "api"}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    let script = seen.borrow()[0].clone();
    assert!(script.contains("cd '/ws/api' || exit 1"), "{script}");
    assert!(script.ends_with("exec '/Users/u/.pyenv/versions/3.12.1/bin/python3' '-m' 'venv' '.venv'\n"), "{script}");
    // A progress task, watched through `host::start`, never one blocking call.
    assert_eq!(h.tasks().len(), 1);
    assert_eq!(crate::util::calls::count("start"), 1);
    // The new environment is the first interpreter of the form, with its version.
    assert_eq!(r[0]["context"]["pythons"], json!([{"path": "/ws/api/.venv", "version": "3.12.1"}, {"path": "/usr", "version": "3.9.6"}]));
    assert_eq!(s.context["pythons"], r[0]["context"]["pythons"], "kept in the session for later form rebuilds");
    assert_eq!(seen.borrow()[1], "'/ws/api/.venv/bin/python3' '--version'");
    assert_eq!(notes(&h, NotificationLevel::Info), ["Created /ws/api/.venv"]);
}

#[test]
fn create_venv_on_windows_runs_python_exe_and_names_the_scripts_folder_interpreter() {
    let h = host_on(Platform::Windows);
    let seen = answering(&h, Platform::Windows, 0, "Python 3.12.1\r\n", "");
    let mut s = session(Platform::Windows);
    let r = act("createVenv", json!({"pythonPath": "C:\\Python312", "projectPath": "api"}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    let script = seen.borrow()[0].clone();
    assert!(script.contains("Set-Location -LiteralPath 'C:\\ws\\api'"), "{script}");
    assert!(script.contains("& 'C:\\Python312\\python.exe' '-m' 'venv' '.venv'"), "{script}");
    assert!(seen.borrow()[1].starts_with("& 'C:\\ws\\api\\.venv\\Scripts\\python.exe' '--version'"), "{}", seen.borrow()[1]);
    assert_eq!(r[0]["context"]["pythons"][0], json!({"path": "C:\\ws\\api\\.venv", "version": "3.12.1"}));
}

#[test]
fn create_venv_with_no_interpreter_chosen_uses_python3_from_the_path() {
    let h = host_on(Platform::Linux);
    let seen = answering(&h, Platform::Linux, 0, "", "");
    let mut s = session(Platform::Linux);
    act("createVenv", json!({"pythonPath": "", "projectPath": ""}), &mut s).unwrap();
    let script = seen.borrow()[0].clone();
    assert!(script.contains("cd '/ws' || exit 1"), "{script}");
    assert!(script.ends_with("exec 'python3' '-m' 'venv' '.venv'\n"), "{script}");
}

#[test]
fn an_existing_entry_for_the_environment_is_replaced_not_duplicated() {
    let h = host_on(Platform::Mac);
    answering(&h, Platform::Mac, 0, "Python 3.12.1\n", "");
    let mut s = session(Platform::Mac);
    s.context["pythons"] = json!([{"path": "/usr"}, {"path": "/ws/api/.venv"}]);
    let r = act("createVenv", json!({"pythonPath": "/usr", "projectPath": "api"}), &mut s).unwrap();
    assert_eq!(r[0]["context"]["pythons"], json!([{"path": "/ws/api/.venv", "version": "3.12.1"}, {"path": "/usr"}]));
}

#[test]
fn a_failing_venv_shows_why_in_the_dialog_and_a_toast() {
    let h = host_on(Platform::Mac);
    answering(&h, Platform::Mac, 1, "", "Error: Command '[...ensurepip...]' returned non-zero exit status 1.\n");
    let mut s = session(Platform::Mac);
    let r = act("createVenv", json!({"pythonPath": "/usr", "projectPath": "api"}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["error", "schemaUpdate"], "the page's busy state clears");
    let msg = r[0]["message"].as_str().unwrap();
    assert!(msg.starts_with("Creating .venv failed (exit code 1):"), "{msg}");
    assert!(msg.contains("ensurepip"), "{msg}");
    assert_eq!(notes(&h, NotificationLevel::Error), [msg]);
    assert_eq!(s.context["pythons"], json!([{"path": "/usr", "version": "3.9.6"}]), "nothing is added");
}

#[test]
fn a_missing_interpreter_is_reported_by_the_shell_output() {
    let h = host_on(Platform::Mac);
    answering(&h, Platform::Mac, 127, "", "sh: /nope/bin/python3: No such file or directory\n");
    let mut s = session(Platform::Mac);
    let r = act("createVenv", json!({"pythonPath": "/nope", "projectPath": "api"}), &mut s).unwrap();
    assert!(r[0]["message"].as_str().unwrap().contains("No such file or directory"), "{r:?}");
}

#[test]
fn a_venv_that_hangs_is_killed_at_the_cap_with_a_clear_error() {
    let h = host_on(Platform::Mac);
    let killed = crate::proc::test::hanging(60_000, "Collecting setuptools\n");
    let mut s = session(Platform::Mac);
    let r = act("createVenv", json!({"pythonPath": "/usr", "projectPath": "api"}), &mut s).unwrap();
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert!(killed.get(), "the process is killed");
    assert_eq!(kinds(&r), ["error", "schemaUpdate"]);
    let msg = r[0]["message"].as_str().unwrap();
    assert!(msg.starts_with("Creating .venv did not finish within 5 minutes and was stopped."), "{msg}");
    assert!(msg.contains("Collecting setuptools"), "{msg}");
    assert_eq!(notes(&h, NotificationLevel::Error).len(), 1);
}

#[test]
fn cancelling_the_task_only_ends_the_busy_state() {
    let h = host_on(Platform::Mac);
    let s = session(Platform::Mac);
    let r = failed(&s, "Creating .venv", &Failure::Cancelled);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert!(notes(&h, NotificationLevel::Error).is_empty());
}

#[test]
fn a_project_path_outside_the_project_is_refused() {
    let h = host_on(Platform::Mac);
    let seen = answering(&h, Platform::Mac, 0, "", "");
    let mut s = session(Platform::Mac);
    for path in ["../other", "a/../../x", "..\\x", "/etc", "\\x", "C:\\x", "c:/x"] {
        let r = act("createVenv", json!({"pythonPath": "/usr", "projectPath": path}), &mut s).unwrap();
        assert_eq!(kinds(&r), ["error"], "{path}");
    }
    assert!(seen.borrow().is_empty(), "nothing ran");
}

#[test]
fn a_denied_shell_is_an_error_not_a_crash() {
    let h = MockHost::install().with_capabilities(&["project.read"]);
    h.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    let mut s = session(Platform::Mac);
    let r = act("createVenv", json!({"pythonPath": "/usr", "projectPath": "api"}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["error", "schemaUpdate"]);
    assert!(r[0]["message"].as_str().unwrap().starts_with("Creating .venv could not start:"), "{r:?}");
}

// ---- pipInstall ----

#[test]
fn pip_install_runs_python_m_pip_install_in_the_project_root() {
    let h = host_on(Platform::Mac);
    let seen = answering(&h, Platform::Mac, 0, "Successfully installed uvicorn-0.30.0\n", "");
    let mut s = session(Platform::Mac);
    let r = act("pipInstall", json!({"pythonPath": "/ws/api/.venv", "package": "uvicorn"}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    let script = seen.borrow()[0].clone();
    assert!(script.contains("cd '/ws' || exit 1"), "{script}");
    assert!(script.ends_with("exec '/ws/api/.venv/bin/python3' '-m' 'pip' 'install' 'uvicorn'\n"), "{script}");
    assert_eq!(h.tasks().len(), 1);
    assert_eq!(crate::util::calls::count("start"), 1);
    assert_eq!(notes(&h, NotificationLevel::Info), ["Installed uvicorn."]);
}

#[test]
fn pip_install_on_windows_uses_the_venv_scripts_python() {
    let h = host_on(Platform::Windows);
    let seen = answering(&h, Platform::Windows, 0, "", "");
    let mut s = session(Platform::Windows);
    act("pipInstall", json!({"pythonPath": "C:\\ws\\api\\.venv", "package": "flask"}), &mut s).unwrap();
    let script = seen.borrow()[0].clone();
    assert!(script.contains("Set-Location -LiteralPath 'C:\\ws'"), "{script}");
    assert!(script.contains("& 'C:\\ws\\api\\.venv\\Scripts\\python.exe' '-m' 'pip' 'install' 'flask'"), "{script}");
}

#[test]
fn a_package_is_one_argument_and_never_an_option() {
    let h = host_on(Platform::Mac);
    let seen = answering(&h, Platform::Mac, 0, "", "");
    let mut s = session(Platform::Mac);
    act("pipInstall", json!({"pythonPath": "/usr", "package": "pkg[extra]>=1.0"}), &mut s).unwrap();
    assert!(seen.borrow()[0].ends_with("'pip' 'install' 'pkg[extra]>=1.0'\n"), "{}", seen.borrow()[0]);
    for bad in ["", "  ", "--index-url=http://x", "-r req.txt", "a b", "a\nb"] {
        let r = act("pipInstall", json!({"pythonPath": "/usr", "package": bad}), &mut s).unwrap();
        assert_eq!(kinds(&r), ["error"], "{bad:?}");
    }
    assert_eq!(seen.borrow().len(), 1, "only the valid one ran");
}

#[test]
fn a_failing_pip_install_shows_pips_message() {
    let h = host_on(Platform::Mac);
    answering(&h, Platform::Mac, 1, "", "ERROR: Could not find a version that satisfies the requirement nosuchpkg\nERROR: No matching distribution found for nosuchpkg\n");
    let mut s = session(Platform::Mac);
    let r = act("pipInstall", json!({"pythonPath": "/usr", "package": "nosuchpkg"}), &mut s).unwrap();
    assert_eq!(kinds(&r), ["error", "schemaUpdate"]);
    let msg = r[0]["message"].as_str().unwrap();
    assert!(msg.starts_with("pip install nosuchpkg failed (exit code 1):"), "{msg}");
    assert!(msg.contains("No matching distribution found"), "{msg}");
    assert_eq!(notes(&h, NotificationLevel::Error), [msg]);
}

#[test]
fn a_slow_install_survives_many_minutes_and_is_killed_at_its_cap() {
    // A 14-minute install finishes: the task budget is renewed on every poll.
    let h = host_on(Platform::Mac);
    let killed = crate::proc::test::scripted(&["Collecting torch\n"; 839], 0, 1_000);
    let mut s = session(Platform::Mac);
    let r = act("pipInstall", json!({"pythonPath": "/usr", "package": "torch"}), &mut s).unwrap();
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert_eq!(kinds(&r), ["schemaUpdate"]);
    assert!(!killed.get());
    assert!(h.tasks()[0].reports.len() >= 839, "progress is reported on every poll");
    // One that never ends is stopped at the cap.
    let h = host_on(Platform::Mac);
    let killed = crate::proc::test::hanging(30_000, "Downloading torch-2.3.0 (800 MB)\n");
    let r = act("pipInstall", json!({"pythonPath": "/usr", "package": "torch"}), &mut s).unwrap();
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert!(killed.get());
    let msg = r[0]["message"].as_str().unwrap();
    assert!(msg.starts_with("pip install torch did not finish within 15 minutes and was stopped."), "{msg}");
    assert!(msg.contains("Downloading torch"), "{msg}");
    assert_eq!(notes(&h, NotificationLevel::Error).len(), 1);
}

#[test]
fn other_messages_are_not_handled_and_a_closed_project_is_an_error() {
    let _h = host_on(Platform::Mac);
    let mut s = session(Platform::Mac);
    for other in ["recomputeClasspath", "loadTasks", "detectPort", "validateProjectPath"] {
        assert_eq!(act(other, json!({}), &mut s), None, "{other}");
    }
    let mut gone = EditorSession::new(Mode::Create, "python", "/not-open", "");
    let r = act("createVenv", json!({}), &mut gone).unwrap();
    assert_eq!(r[0]["message"], "The project of this configuration is not open.");
}
