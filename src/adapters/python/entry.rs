//! What the project's source says: scripts with a `__main__` guard and packages with a
//! `__main__.py` (`findEntryPoints.ts`), ASGI / WSGI / Celery app instances (`findAsgiApps.ts`),
//! Django's `manage.py` and the port (`detectPythonPort.ts`).
//!
//! The TS code walks the directory tree; here the project index lists the `*.py` files (it leaves
//! out what the IDE ignores, e.g. virtual environments), which are then filtered with the same
//! skip lists and depth limits.

use std::sync::LazyLock;

use regex::Regex;

use super::frameworks::default_port;
use crate::adapters::java_shared::fs::Fs;

/// Upper bound of the `.py` files the index lists for a scan.
const LIST_LIMIT: u32 = 20_000;
/// Upper bound of the files read by the scans of one detection (the TS walks read until they are done).
pub const MAX_READS: usize = 3_000;

/// The file reads the scans of one detection may still make; shared so a large project cannot
/// spend the slow detection's time budget before the interpreters are probed.
pub struct ReadBudget(pub usize);

impl ReadBudget {
    pub fn new() -> ReadBudget {
        ReadBudget(MAX_READS)
    }

    /// Takes one read; false when none is left.
    fn take(&mut self) -> bool {
        if self.0 == 0 {
            return false;
        }
        self.0 -= 1;
        true
    }
}

impl Default for ReadBudget {
    fn default() -> Self {
        Self::new()
    }
}

const SKIP_DIRS: [&str; 15] = [
    ".git", ".venv", "venv", "env", "node_modules", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", "dist", "build", ".tox", ".nox",
    ".eggs", "site-packages",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryPoints {
    /// Paths relative to the project folder, `/`-separated.
    pub scripts: Vec<String>,
    /// Dotted module names.
    pub modules: Vec<String>,
}

/// An `app = FastAPI()`-style instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsgiApp {
    pub module: String,
    pub attr: String,
    /// `fastapi` | `flask` | `starlette` | `celery`
    pub framework: &'static str,
}

impl AsgiApp {
    /// `<module>:<attr>`, what uvicorn and gunicorn take.
    pub fn reference(&self) -> String {
        format!("{}:{}", self.module, self.attr)
    }
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

/// `if __name__ == "__main__":` alone on its line (either quotes, leading whitespace).
pub fn is_main_guard_line(line: &str) -> bool {
    static GUARD: LazyLock<Regex> = LazyLock::new(|| re(r#"^\s*if\s+__name__\s*==\s*['"]__main__['"]\s*:\s*$"#));
    GUARD.is_match(line)
}

/// `src/mypkg/cli.py` -> `mypkg.cli` (with the `src` prefix); `mypkg/__main__.py` -> `mypkg`;
/// empty for a path that is not a `.py` file.
pub fn split_dotted_from_path(relative_path: &str, source_prefix: &str) -> String {
    let mut rel = relative_path.replace('\\', "/");
    if !source_prefix.is_empty() {
        if let Some(rest) = rel.strip_prefix(&format!("{source_prefix}/")) {
            rel = rest.to_string();
        }
    }
    if let Some(head) = rel.strip_suffix("/__main__.py") {
        rel = head.to_string();
    } else if let Some(head) = rel.strip_suffix(".py") {
        rel = head.to_string();
    } else {
        return String::new();
    }
    rel.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(".")
}

/// `["src", ""]` when the project has a `src` folder, else `[""]`.
fn source_prefixes(fs: &Fs, dir: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    if fs.exists(&fs.child(dir, "src")) {
        out.push("src");
    }
    out.push("");
    out
}

fn match_prefix<'a>(rel: &str, prefixes: &[&'a str]) -> &'a str {
    prefixes.iter().copied().find(|p| !p.is_empty() && rel.starts_with(&format!("{p}/"))).unwrap_or("")
}

/// The `.py` files under `dir` (relative, in the order of a depth-first walk by name) that the
/// walk would reach: no hidden or skipped folders, at most `max_dirs` folders deep.
fn python_files(fs: &Fs, dir: &str, max_dirs: usize, skip: &[&str]) -> Vec<String> {
    let mut files: Vec<String> = fs
        .find(dir, "**/*.py", LIST_LIMIT)
        .into_iter()
        .filter(|rel| {
            let segs: Vec<&str> = rel.split('/').collect();
            let (name, dirs) = segs.split_last().expect("a path has a segment");
            dirs.len() <= max_dirs
                && !name.starts_with('.')
                && dirs.iter().all(|d| !d.starts_with('.') && !SKIP_DIRS.contains(d) && !skip.contains(d))
        })
        .collect();
    files.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    files
}

/// `findEntryPoints`: at most 50 scripts and 50 modules, folders up to 6 deep.
pub fn find_entry_points(fs: &Fs, dir: &str, budget: &mut ReadBudget) -> EntryPoints {
    let prefixes = source_prefixes(fs, dir);
    let mut out = EntryPoints::default();
    for rel in python_files(fs, dir, 6, &[]) {
        if out.scripts.len() >= 50 && out.modules.len() >= 50 {
            break;
        }
        if rel.rsplit('/').next() == Some("__main__.py") {
            let dotted = split_dotted_from_path(&rel, match_prefix(&rel, &prefixes));
            if !dotted.is_empty() && out.modules.len() < 50 {
                out.modules.push(dotted);
            }
            continue;
        }
        if out.scripts.len() >= 50 || !budget.take() {
            continue;
        }
        if fs.read_in(dir, &rel).is_some_and(|text| text.split('\n').any(is_main_guard_line)) {
            out.scripts.push(rel);
        }
    }
    out
}

/// `findAsgiApps`: the first app instance of each file (folders up to 4 deep, `tests` skipped), at most 10.
pub fn find_asgi_apps(fs: &Fs, dir: &str, budget: &mut ReadBudget) -> Vec<AsgiApp> {
    static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        ["fastapi:FastAPI", "flask:Flask", "starlette:Starlette", "celery:Celery"]
            .iter()
            .map(|p| {
                let (fw, ctor) = p.split_once(':').expect("pair");
                (fw, re(&format!(r"(?m)^(\s*)([A-Za-z_]\w*)\s*(?::\s*[\w\[\].,\s]+)?\s*=\s*{ctor}\s*\(")))
            })
            .collect()
    });
    let prefixes = source_prefixes(fs, dir);
    let mut out: Vec<AsgiApp> = Vec::new();
    for rel in python_files(fs, dir, 4, &["tests", "test"]) {
        if out.len() >= 10 || budget.0 == 0 {
            break;
        }
        budget.take();
        let Some(text) = fs.read_in(dir, &rel) else { continue };
        for (framework, ctor) in PATTERNS.iter() {
            let Some(m) = ctor.captures(&text) else { continue };
            let module = relative_to_dotted(&rel, match_prefix(&rel, &prefixes));
            if module.is_empty() {
                break;
            }
            out.push(AsgiApp { module, attr: m[2].to_string(), framework });
            break;
        }
    }
    out
}

/// `app/main.py` -> `app.main`; a package's `__init__.py` is the package.
fn relative_to_dotted(rel: &str, prefix: &str) -> String {
    let mut r = rel.to_string();
    if !prefix.is_empty() {
        if let Some(rest) = r.strip_prefix(&format!("{prefix}/")) {
            r = rest.to_string();
        }
    }
    if let Some(head) = r.strip_suffix(".py") {
        r = head.to_string();
    }
    if let Some(head) = r.strip_suffix("/__init__") {
        r = head.to_string();
    }
    r.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(".")
}

/// `findDjangoProject`: `manage.py` or `src/manage.py` of the project folder.
pub fn find_django_project(fs: &Fs, dir: &str) -> Option<String> {
    ["manage.py", "src/manage.py"].into_iter().find(|c| fs.exists(&fs.child(dir, c))).map(String::from)
}

/// An explicit port of a Procfile line: `--port <n>`, `-p <n>` or `:<n>` (as in `-b host:port`).
pub fn parse_procfile_port(line: &str) -> Option<u32> {
    static FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"(?:--port|-p)\s+(\d+)"));
    static BIND: LazyLock<Regex> = LazyLock::new(|| re(r":(\d{2,5})\b"));
    FLAG.captures(line).or_else(|| BIND.captures(line)).and_then(|m| m[1].parse().ok())
}

/// `detectPythonPort`: a port of the `Procfile`, else the framework's convention.
pub fn detect_python_port(fs: &Fs, dir: &str, framework: &str) -> Option<u32> {
    if let Some(text) = fs.read_in(dir, "Procfile") {
        if let Some(port) = text.split('\n').find_map(parse_procfile_port) {
            return Some(port);
        }
    }
    default_port(framework)
}
