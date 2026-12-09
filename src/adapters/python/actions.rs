//! The `createVenv` and `pipInstall` messages of the editor page (`EditorPanel.ts` ran them in a
//! terminal; here they run behind a progress task, so the user sees them work and the dialog gets
//! the outcome). `pip install` can take minutes: the process runs through
//! [`crate::proc::run_script_watched`] (polled, the task budget renewed on every poll, our own
//! cap and the task's Cancel kill it) and every failure ends in a notification and a dialog error.

use openidea_plugin::{host, NotificationLevel, ProcessOutput, Project};
use serde_json::{json, Value};

use super::interpreters::{self, Interp};
use crate::adapters::java_shared::discover::{schema_update, tail_of};
use crate::adapters::java_shared::not_open_reply;
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{render_script, LaunchSpec};
use crate::proc::{run_script_watched, WatchError};
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::VarCtx;

/// `python -m venv` copies or links an interpreter and runs `ensurepip`: seconds, rarely a minute.
pub const VENV_CAP_MS: u64 = 5 * 60_000;
/// `pip install` of a big package (numpy, torch) on a slow line.
pub const PIP_CAP_MS: u64 = 15 * 60_000;

pub struct Actions;
pub static ACTIONS: Actions = Actions;

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "createVenv" | "pipInstall") {
            return None;
        }
        let Some(project) = session.project() else { return Some(not_open_reply()) };
        Some(match cmd {
            "createVenv" => create_venv(&project, msg, session),
            _ => pip_install(&project, msg, session),
        })
    }
}

fn error(message: &str) -> Value {
    json!({"cmd": "error", "message": message})
}

/// What went wrong with a Python run, as the user is told.
fn describe(what: &str, err: &Failure) -> String {
    match err {
        Failure::TimedOut { cap_ms, stderr } => {
            let tail = tail_of(stderr, 600).trim();
            let last = if tail.is_empty() { String::new() } else { format!("\n\nLast output:\n{tail}") };
            format!("{what} did not finish within {} minutes and was stopped. Run it again, or run it in a terminal.{last}", cap_ms / 60_000)
        }
        Failure::Exited { status, output } => {
            let code = status.map_or_else(|| "ended by a signal".to_string(), |c| format!("exit code {c}"));
            let tail = tail_of(output, 800).trim();
            if tail.is_empty() { format!("{what} failed ({code}).") } else { format!("{what} failed ({code}):\n{tail}") }
        }
        Failure::Host(m) => format!("{what} could not start: {m}"),
        Failure::Cancelled => format!("{what} was cancelled."),
    }
}

pub(super) enum Failure {
    TimedOut { cap_ms: u64, stderr: String },
    Exited { status: Option<i32>, output: String },
    Host(String),
    Cancelled,
}

/// Runs `spec` under `task`; success is exit code 0.
fn run(project: &Project, spec: &LaunchSpec, title: &str, p: Platform, task: &host::Task, cap_ms: u64) -> Result<ProcessOutput, Failure> {
    let script = render_script(spec, title, p);
    match run_script_watched(project, &script, task, cap_ms) {
        Ok(out) if out.status == Some(0) => Ok(out),
        Ok(out) => {
            let output = if out.stderr.trim().is_empty() { out.stdout.clone() } else { out.stderr.clone() };
            Err(Failure::Exited { status: out.status, output })
        }
        Err(WatchError::TimedOut { stderr }) => Err(Failure::TimedOut { cap_ms, stderr }),
        Err(WatchError::Cancelled) => Err(Failure::Cancelled),
        Err(WatchError::Host(m)) => Err(Failure::Host(m)),
    }
}

/// The outcome of a failed run: a toast and the dialog's error (a cancel only ends the busy state).
pub(super) fn failed(session: &EditorSession, what: &str, err: &Failure) -> Vec<Value> {
    if matches!(err, Failure::Cancelled) {
        return vec![schema_update(session)];
    }
    let text = describe(what, err);
    host::log(openidea_plugin::LogLevel::Warn, &text);
    host::notify(NotificationLevel::Error, "Run Configurations", &text);
    vec![error(&text), schema_update(session)]
}

fn text<'a>(msg: &'a Value, key: &str) -> &'a str {
    msg.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// `createVenv`: `<python> -m venv .venv` in the project folder; the new environment joins the
/// interpreters of the form.
fn create_venv(project: &Project, msg: &Value, session: &mut EditorSession) -> Vec<Value> {
    let p = platform::current();
    let Ok(root) = project.root() else { return not_open_reply() };
    let project_path = text(msg, "projectPath");
    let bytes = project_path.as_bytes();
    let absolute = project_path.starts_with(['/', '\\']) || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':');
    if absolute || project_path.split(['/', '\\']).any(|s| s == "..") {
        return vec![error("The project path must be a folder inside the project.")];
    }
    let dir = p.join(&root, project_path);
    let vars = VarCtx { workspace_folder: root.clone(), cwd: dir.clone(), platform: p };
    let spec = LaunchSpec {
        cwd: Word::lit(&dir),
        env: vec![],
        path_prepend: vec![],
        program: interpreters::program(text(msg, "pythonPath"), &vars),
        args: ["-m", "venv", ".venv"].iter().map(|a| Word::lit(a)).collect(),
        files: vec![],
        on_exit: None,
    };
    let venv = p.join(&dir, ".venv");
    host::log(openidea_plugin::LogLevel::Info, &format!("createVenv: {} -m venv .venv in {dir}", interpreters::bin_path(text(msg, "pythonPath"), p)));
    let (outcome, version) = {
        let task = host::begin_task("Creating .venv", true);
        match run(project, &spec, "Create .venv", p, &task, VENV_CAP_MS) {
            Ok(_) => {
                let version = crate::probe::tool_version(project, &interpreters::bin_path(&venv, p), "--version").and_then(|l| interpreters::parse_python_version(&l));
                (Ok(()), version)
            }
            Err(e) => (Err(e), None),
        }
    };
    if let Err(e) = outcome {
        return failed(session, "Creating .venv", &e);
    }
    host::notify(NotificationLevel::Info, "Run Configurations", &format!("Created {venv}"));
    add_interpreter(session, Interp { path: venv, version }, p);
    vec![schema_update(session)]
}

/// Puts `new` first among the form's interpreters (replacing an entry of the same path).
fn add_interpreter(session: &mut EditorSession, new: Interp, p: Platform) {
    let same = |a: &str, b: &str| if p.is_windows() { a.eq_ignore_ascii_case(b) } else { a == b };
    let mut list: Vec<Value> = session.context.get("pythons").and_then(Value::as_array).cloned().unwrap_or_default();
    list.retain(|v| !v.get("path").and_then(Value::as_str).is_some_and(|x| same(x, &new.path)));
    list.insert(0, new.to_json());
    session.context["pythons"] = Value::Array(list);
}

/// A PyPI requirement the form offers (`uvicorn`, `pkg[extra]>=1`): never an option of pip.
fn valid_package(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// `pipInstall`: `<python> -m pip install <package>` in the project root.
fn pip_install(project: &Project, msg: &Value, session: &mut EditorSession) -> Vec<Value> {
    let p = platform::current();
    let Ok(root) = project.root() else { return not_open_reply() };
    let package = text(msg, "package");
    if !valid_package(package) {
        return vec![error(&format!("\"{package}\" is not a package name pip can install."))];
    }
    let vars = VarCtx { workspace_folder: root.clone(), cwd: root.clone(), platform: p };
    let spec = LaunchSpec {
        cwd: Word::lit(&root),
        env: vec![],
        path_prepend: vec![],
        program: interpreters::program(text(msg, "pythonPath"), &vars),
        args: ["-m", "pip", "install"].iter().map(|a| Word::lit(a)).chain([Word::lit(package)]).collect(),
        files: vec![],
        on_exit: None,
    };
    host::log(openidea_plugin::LogLevel::Info, &format!("pipInstall: {} -m pip install {package}", interpreters::bin_path(text(msg, "pythonPath"), p)));
    let what = format!("pip install {package}");
    let outcome = {
        let task = host::begin_task(&format!("Installing {package}"), true);
        run(project, &spec, &what, p, &task, PIP_CAP_MS)
    };
    match outcome {
        Ok(_) => {
            host::notify(NotificationLevel::Info, "Run Configurations", &format!("Installed {package}."));
            vec![schema_update(session)]
        }
        Err(e) => failed(session, &what, &e),
    }
}
