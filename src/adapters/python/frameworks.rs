//! Framework detection (`detectFrameworks.ts`) and the framework table (`frameworkCommands.ts`,
//! `FRAMEWORK_M_TARGET` of `buildPythonCommand.ts`).
//!
//! `pyproject.toml` is read with the same tiny line-oriented scanner as the TS code (no TOML
//! parser). Search order: the project folder and up to four parent folders (stopping at a `.git`
//! boundary) for `pyproject.toml`, `requirements*.txt` and `setup.cfg`; then the `import` lines of
//! the `*.py` files directly in the project folder.

use std::sync::LazyLock;

use regex::Regex;

use crate::adapters::java_shared::fs::{parent, Fs};
use crate::probe;

/// One framework of the Python form.
struct Spec {
    name: &'static str,
    default_port: Option<u32>,
    /// Suggested framework commands; the first is the default.
    commands: &'static [&'static str],
    /// `FRAMEWORK_M_TARGET`: `Some(m)` runs `-m m`, `None` passes the command through.
    m_target: Option<&'static str>,
}

const SPECS: [Spec; 9] = [
    Spec {
        name: "django",
        default_port: Some(8000),
        commands: &["runserver", "runserver 0.0.0.0:8000", "migrate", "makemigrations", "shell", "createsuperuser", "test", "collectstatic"],
        m_target: Some("django"),
    },
    Spec { name: "fastapi", default_port: Some(8000), commands: &["app:main --reload"], m_target: Some("uvicorn") },
    Spec { name: "flask", default_port: Some(5000), commands: &["--app app run", "--app app run --debug"], m_target: Some("flask") },
    Spec { name: "uvicorn", default_port: Some(8000), commands: &["app:main", "app:main --reload"], m_target: Some("uvicorn") },
    Spec {
        name: "gunicorn",
        default_port: Some(8000),
        commands: &["app:app -b 0.0.0.0:8000", "app:app -w 4 -b 0.0.0.0:8000"],
        m_target: Some("gunicorn"),
    },
    Spec {
        name: "celery",
        default_port: None,
        commands: &["-A celery_app worker --loglevel=info", "-A celery_app beat"],
        m_target: Some("celery"),
    },
    Spec { name: "typer", default_port: None, commands: &[], m_target: None },
    Spec { name: "starlette", default_port: Some(8000), commands: &["app:main"], m_target: Some("uvicorn") },
    Spec { name: "click", default_port: None, commands: &[], m_target: None },
];

fn spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.name == name)
}

/// The values of the framework select (`PythonFrameworkSchema` without the empty one).
pub fn framework_names() -> impl Iterator<Item = &'static str> {
    SPECS.iter().map(|s| s.name)
}

/// How a framework is started.
#[derive(Debug, PartialEq, Eq)]
pub enum MTarget {
    /// `python -m <module> <command>`.
    Module(&'static str),
    /// typer / click: the command is the invocation.
    Passthrough,
    /// Not in the table: the framework name is the `-m` target.
    Unknown,
}

pub fn m_target(framework: &str) -> MTarget {
    match spec(framework) {
        Some(Spec { m_target: Some(m), .. }) => MTarget::Module(m),
        Some(_) => MTarget::Passthrough,
        None => MTarget::Unknown,
    }
}

/// `defaultPortForFramework`.
pub fn default_port(framework: &str) -> Option<u32> {
    spec(framework).and_then(|s| s.default_port)
}

/// `FRAMEWORK_COMMANDS[framework].commands`.
pub fn commands(framework: &str) -> &'static [&'static str] {
    spec(framework).map_or(&[], |s| s.commands)
}

/// A framework found in the project and the file that names it (relative to the project folder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameworkHit {
    pub name: &'static str,
    pub source: String,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

/// `[extras]`, then the version specifier, then whitespace.
fn strip_version_and_extras(s: &str) -> String {
    static EXTRAS: LazyLock<Regex> = LazyLock::new(|| re(r"\[.*?\]"));
    static VERSION: LazyLock<Regex> = LazyLock::new(|| re(r"[<>=!~].*$"));
    let no_extras = EXTRAS.replacen(s, 1, "");
    VERSION.replace(&no_extras, "").trim().to_string()
}

/// `sliceSection`: the text after the header line up to the next line that starts with `[`.
/// (A header on the last line without a newline slices from the start, as `indexOf` + 1 does.)
fn slice_section<'a>(toml: &'a str, header: &str) -> Option<&'a str> {
    static NEXT: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\["));
    let start = toml.find(header)?;
    let after = toml[start..].find('\n').map_or(0, |i| start + i + 1);
    let rest = &toml[after..];
    Some(NEXT.find(rest).map_or(rest, |m| &rest[..m.start()]))
}

fn drop_comment(line: &str) -> &str {
    line.find('#').map_or(line, |i| &line[..i])
}

/// `^["']|["']$` removed.
fn strip_quotes(s: &str) -> &str {
    let s = s.strip_prefix(['"', '\'']).unwrap_or(s);
    s.strip_suffix(['"', '\'']).unwrap_or(s)
}

/// PEP 621: `[project] dependencies = ["foo", "bar>=1.0", …]`.
pub fn parse_pyproject_dependencies(toml: &str) -> Vec<String> {
    let Some(section) = slice_section(toml, "[project]") else { return vec![] };
    let Some(dep) = section.find("dependencies") else { return vec![] };
    let Some(open) = section[dep..].find('[').map(|i| dep + i) else { return vec![] };
    // The matching closing bracket, accounting for brackets inside entries (`uvicorn[standard]`).
    let mut depth = 0i32;
    let mut close = None;
    for (i, ch) in section[open..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else { return vec![] };
    section[open + 1..close]
        .split([',', '\n'])
        .map(|s| drop_comment(s).trim())
        .filter(|s| !s.is_empty())
        .map(strip_quotes)
        .map(strip_version_and_extras)
        .filter(|s| !s.is_empty())
        .collect()
}

/// Poetry: the keys of `[tool.poetry.dependencies]`, without `python`.
pub fn parse_poetry_dependencies(toml: &str) -> Vec<String> {
    let Some(section) = slice_section(toml, "[tool.poetry.dependencies]") else { return vec![] };
    section
        .lines()
        .map(|l| drop_comment(l).trim())
        .filter(|l| !l.is_empty() && !l.starts_with('['))
        .filter_map(|l| l.split_once('=').map(|(k, _)| k.trim()))
        .filter(|k| !k.is_empty() && *k != "python")
        .map(String::from)
        .collect()
}

/// `requirements.txt` without pins, extras, comments, options and hash markers.
pub fn parse_requirements_txt(text: &str) -> Vec<String> {
    static CONTINUATION: LazyLock<Regex> = LazyLock::new(|| re(r"\s*\\\s*$"));
    text.lines()
        .map(|raw| drop_comment(raw).trim())
        .filter(|l| !l.is_empty() && !l.starts_with('-'))
        .map(|l| strip_version_and_extras(&CONTINUATION.replace(l, "")))
        .filter(|p| !p.is_empty())
        .collect()
}

/// `setup.cfg`: the `install_requires` list of `[options]`.
pub fn parse_setup_cfg_install_requires(cfg: &str) -> Vec<String> {
    let Some(section) = slice_section(cfg, "[options]") else { return vec![] };
    let Some(idx) = section.find("install_requires") else { return vec![] };
    // The next option (`packages = find:`) ends the list; a pin (`django>=4`, `celery==5`) does not.
    static NEXT_KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w.-]+\s*=([^=]|$)"));
    let mut items = Vec::new();
    for l in section[idx..].lines().skip(1).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('[')) {
        if NEXT_KEY.is_match(l) {
            break;
        }
        items.push(strip_version_and_extras(l));
    }
    items.retain(|i| !i.is_empty());
    items
}

fn known(name: &str) -> Option<&'static str> {
    framework_names().find(|f| *f == name)
}

/// The known frameworks among `packages` (names normalised like pip: lower case, `_` as `-`).
pub fn known_frameworks_from_packages(packages: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for p in packages {
        if let Some(fw) = known(&p.to_lowercase().replace('_', "-")) {
            if !out.contains(&fw) {
                out.push(fw);
            }
        }
    }
    out
}

/// `import <fw>` / `from <fw>[.…] import` at the start of a (trimmed) line.
pub fn parse_import_statements(text: &str) -> Vec<&'static str> {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:from|import)\s+([\w.]+)"));
    let mut found: Vec<&'static str> = Vec::new();
    for raw in text.split('\n') {
        let Some(m) = IMPORT.captures(raw.trim()) else { continue };
        let top = m[1].split('.').next().unwrap_or("").to_lowercase();
        if let Some(fw) = known(&top) {
            if !found.contains(&fw) {
                found.push(fw);
            }
        }
    }
    found
}

/// The project folder plus up to `max_parents` ancestors, stopping at a `.git` boundary.
fn metadata_dirs(fs: &Fs, root: &str, max_parents: usize) -> Vec<String> {
    let mut out = vec![root.to_string()];
    let mut current = root.to_string();
    for _ in 0..max_parents {
        let Some(par) = parent(&current).filter(|p| *p != current) else { break };
        if fs.exists(&fs.child(&current, ".git")) {
            break;
        }
        out.push(par.clone());
        current = par;
    }
    out
}

/// Names of the files directly in `dir` matching `glob` / `matches` (sorted): the project index
/// inside the project, the shell outside it.
pub fn files_named(fs: &Fs, dir: &str, glob: &str, matches: impl Fn(&str) -> bool) -> Vec<String> {
    let mut names: Vec<String> = if fs.rel(dir).is_some() {
        fs.find(dir, glob, 500).into_iter().filter(|n| !n.contains('/')).collect()
    } else {
        probe::list_dir(fs.project, dir).into_iter().filter(|n| matches(n)).collect()
    };
    names.sort();
    names
}

/// `detectFrameworks`: every known framework in the project's dependency metadata (nearest first),
/// else in its top-level imports.
pub fn detect_frameworks(fs: &Fs, root: &str) -> Vec<FrameworkHit> {
    static REQ: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^requirements.*\.txt$"));
    let mut seen: Vec<FrameworkHit> = Vec::new();
    let mut add = |hits: Vec<&'static str>, source: String| {
        for name in hits {
            if !seen.iter().any(|h| h.name == name) {
                seen.push(FrameworkHit { name, source: source.clone() });
            }
        }
    };
    for (level, dir) in metadata_dirs(fs, root, 4).iter().enumerate() {
        let tag = "../".repeat(level);
        if let Some(pyproject) = fs.read_in(dir, "pyproject.toml") {
            add(known_frameworks_from_packages(&parse_pyproject_dependencies(&pyproject)), format!("{tag}pyproject.toml"));
            add(known_frameworks_from_packages(&parse_poetry_dependencies(&pyproject)), format!("{tag}pyproject.toml"));
        }
        let mut names = files_named(fs, dir, "requirements*.txt", |n| REQ.is_match(n));
        // `requirements.txt` is the project's own; the variants (`-dev`, `-test`) follow.
        names.sort_by_key(|n| n != "requirements.txt");
        for name in names {
            if let Some(text) = fs.read_in(dir, &name).filter(|t| !t.is_empty()) {
                add(known_frameworks_from_packages(&parse_requirements_txt(&text)), format!("{tag}{name}"));
            }
        }
        if let Some(cfg) = fs.read_in(dir, "setup.cfg") {
            add(known_frameworks_from_packages(&parse_setup_cfg_install_requires(&cfg)), format!("{tag}setup.cfg"));
        }
    }
    // Final fallback: the top-level *.py files of the project folder.
    for name in files_named(fs, root, "*.py", |n| n.ends_with(".py")) {
        if let Some(text) = fs.read_in(root, &name) {
            add(parse_import_statements(&text), name.clone());
        }
    }
    seen
}
