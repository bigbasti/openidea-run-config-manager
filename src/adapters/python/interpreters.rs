//! Python interpreters: the IDE's SDKs (`probe::sdks("python")`) and the project's virtual
//! environments, replacing `detectPythons.ts` / `probePythonsStreaming.ts`; `buildPythonCommand.ts`'s
//! `pythonBin` for the launch.
//!
//! An interpreter is named by its install directory (`pythonPath` of the configuration, the
//! `path` of the context entries): `<home>/bin/python3` on Unix, `<home>\python.exe` on Windows
//! and `<venv>\Scripts\python.exe` for a virtual environment (a folder named `.venv`, `venv` or
//! `env`). An interpreter that is not at that place (`/opt/homebrew/bin/python3.12`) is named by
//! its executable. Launching never probes: the executable is derived from the name alone.

use std::sync::LazyLock;

use openidea_plugin::{host, LogLevel, Project, SdkInfo};
use regex::Regex;
use serde_json::{json, Value};

use crate::adapters::java_shared::fs::{base_name, parent, Fs};
use crate::adapters::java_shared::jdks::real_path;
use crate::adapters::java_shared::{path_word, sub_path};
use crate::probe;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::VarCtx;

/// Folder names that hold a project's virtual environment.
pub const VENV_NAMES: [&str; 3] = [".venv", "venv", "env"];

/// `PythonInfo`: an interpreter and, once known, its version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interp {
    pub path: String,
    pub version: Option<String>,
}

impl Interp {
    pub fn path_only(&self) -> Value {
        json!({"path": self.path})
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.path_only();
        if let Some(x) = &self.version {
            v["version"] = json!(x);
        }
        v
    }
}

/// `parsePythonVersion`: `Python 3.12.1` -> `3.12.1` (also `3.13.0a3`).
pub fn parse_python_version(text: &str) -> Option<String> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Python\s+(\d+\.\d+\.\d+(?:[a-z]\d+)?)").expect("regex"));
    VERSION.captures(text).map(|c| c[1].to_string())
}

/// A version the IDE reports (`3.12.1`, `Python 3.12.1`).
fn sdk_version(sdk: &SdkInfo) -> Option<String> {
    let v = sdk.version.as_deref()?.trim();
    parse_python_version(v).or_else(|| v.chars().next().is_some_and(|c| c.is_ascii_digit()).then(|| v.to_string()))
}

fn is_venv_name(name: &str) -> bool {
    VENV_NAMES.iter().any(|v| v.eq_ignore_ascii_case(name))
}

/// Whether `raw` names an executable (`/opt/homebrew/bin/python3.12`, `C:\Python312\python.exe`)
/// rather than an install directory (`C:\Python312`, `/opt/python3`'s sibling `python@3.12`).
fn is_executable_name(raw: &str, p: Platform) -> bool {
    static UNIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^python(\d(\.\d+)*)?$").expect("regex"));
    static WINDOWS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^python(w|\d+(\.\d+)*)?\.exe$").expect("regex"));
    let name = base_name(raw);
    if p.is_windows() { WINDOWS.is_match(name) } else { UNIX.is_match(name) }
}

/// The executable below an install directory.
fn bin_rel(raw: &str, p: Platform) -> String {
    if !p.is_windows() {
        return format!("{}/python3", p.venv_bin());
    }
    let exe = p.tool("python");
    if is_venv_name(base_name(raw)) {
        format!("{}/{exe}", p.venv_bin())
    } else {
        exe
    }
}

/// `pythonBin`: the interpreter of `pythonPath` as a path (blank: `python3` from `PATH`; Windows
/// has no `python3`, so `python.exe`). Used by the probes; the launch uses [`program`].
pub fn bin_path(raw: &str, p: Platform) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return if p.is_windows() { p.tool("python") } else { "python3".to_string() };
    }
    if is_executable_name(raw, p) {
        return raw.to_string();
    }
    p.join(raw, &bin_rel(raw, p))
}

/// [`bin_path`] as a launch word: `~` is the user's home, `${...}` resolve.
pub fn program(raw: &str, vars: &VarCtx) -> Word {
    let p = vars.platform;
    let raw = raw.trim();
    if raw.is_empty() || is_executable_name(raw, p) {
        return if raw.is_empty() { Word::lit(&bin_path("", p)) } else { path_word(raw, vars) };
    }
    sub_path(&path_word(raw, vars), &bin_rel(raw, p), p)
}

fn same(a: &str, b: &str, p: Platform) -> bool {
    let n = |s: &str| {
        let s = s.trim_end_matches(['/', '\\']).replace('\\', "/");
        if p.is_windows() { s.to_lowercase() } else { s }
    };
    n(a) == n(b)
}

fn push_unique(out: &mut Vec<Interp>, path: String, version: Option<String>, p: Platform) {
    if path.is_empty() {
        return;
    }
    match out.iter_mut().find(|i| same(&i.path, &path, p)) {
        Some(existing) => {
            if existing.version.is_none() {
                existing.version = version;
            }
        }
        None => out.push(Interp { path, version }),
    }
}

/// The name of an interpreter found as an executable: its install directory when that is where
/// [`bin_path`] looks, else the executable itself.
fn name_of_binary(bin: &str, home: Option<&str>, p: Platform) -> String {
    let derived = || {
        let dir = parent(bin)?;
        let in_bin = ["bin", "scripts"].iter().any(|n| base_name(&dir).eq_ignore_ascii_case(n));
        if in_bin { parent(&dir) } else { Some(dir) }
    };
    let home = home.filter(|h| !h.is_empty()).map(str::to_string).or_else(derived);
    match home {
        Some(h) if same(&bin_path(&h, p), bin, p) => h,
        _ => bin.to_string(),
    }
}

/// The name of an SDK of the IDE: its `home`, else its `path` (an executable is walked up).
fn name_of_sdk(sdk: &SdkInfo, p: Platform) -> String {
    if is_executable_name(&sdk.path, p) {
        return name_of_binary(&sdk.path, sdk.home.as_deref(), p);
    }
    sdk.home.as_deref().filter(|h| !h.is_empty()).unwrap_or(&sdk.path).trim().to_string()
}

/// The project's virtual environments (`.venv`, `venv`, `env`) that hold an interpreter.
fn project_venvs(fs: &Fs, dir: &str) -> Vec<String> {
    let p = fs.platform;
    let names: &[&str] = if p.is_windows() { &["python.exe"] } else { &["python3", "python"] };
    VENV_NAMES
        .iter()
        .map(|v| fs.child(dir, v))
        .filter(|venv| names.iter().any(|n| fs.exists(&fs.child(venv, &format!("{}/{n}", p.venv_bin())))))
        .collect()
}

/// The interpreters of the project, best first: its virtual environments, then the IDE's Python
/// SDKs (the active one first); when the IDE gives none (`build.read` denied): `$VIRTUAL_ENV` and
/// the `python3` / `python` on `PATH`. Versions the IDE knows are included.
pub fn detect_pythons(project: &Project, fs: &Fs, dir: &str) -> Vec<Interp> {
    let p = platform::current();
    let mut sdks = probe::sdks(project, "python");
    sdks.sort_by_key(|s| !s.active);
    let mut out: Vec<Interp> = Vec::new();
    for venv in project_venvs(fs, dir) {
        push_unique(&mut out, venv, None, p);
    }
    for sdk in &sdks {
        push_unique(&mut out, name_of_sdk(sdk, p), sdk_version(sdk), p);
    }
    // The venvs of the project get the version the IDE knows for them.
    for sdk in &sdks {
        let name = name_of_sdk(sdk, p);
        if let Some(i) = out.iter_mut().find(|i| i.version.is_none() && same(&i.path, &name, p)) {
            i.version = sdk_version(sdk);
        }
    }
    if sdks.is_empty() {
        let env = probe::env(project);
        if let Some(venv) = env.iter().find(|(k, _)| if p.is_windows() { k.eq_ignore_ascii_case("VIRTUAL_ENV") } else { k == "VIRTUAL_ENV" }).map(|(_, v)| v.clone()).filter(|v| !v.is_empty()) {
            if fs.exists(&p.join(&venv, &bin_rel(&venv, p))) {
                push_unique(&mut out, venv, None, p);
            }
        }
        for name in ["python3", "python"] {
            if let Some(bin) = probe::which(project, name) {
                push_unique(&mut out, name_of_binary(&real_path(project, &bin), None, p), None, p);
            }
        }
    }
    host::log(LogLevel::Debug, &format!("python: {} interpreter(s) detected", out.len()));
    out
}

/// Version probes stop once this much time is spent (a hung shim must not use up the task's budget).
pub const PROBE_BUDGET_MS: u64 = 20_000;

/// Fills in `version` by running `<python> --version` for the entries without one; the remaining
/// ones are left blank once [`PROBE_BUDGET_MS`] is spent.
pub fn probe_versions(project: &Project, found: &[Interp]) -> Vec<Interp> {
    let p = platform::current();
    let task = host::begin_task("Detecting Python versions", false);
    let total = found.len() as u32;
    let started = crate::runs::state::now_ms();
    found
        .iter()
        .enumerate()
        .map(|(i, py)| {
            task.report(i as u32, Some(total), Some(&py.path));
            let spent = crate::runs::state::now_ms().saturating_sub(started) >= PROBE_BUDGET_MS;
            let version = py.version.clone().or_else(|| if spent { None } else { probe::tool_version(project, &bin_path(&py.path, p), "--version").and_then(|l| parse_python_version(&l)) });
            Interp { path: py.path.clone(), version }
        })
        .collect()
}
