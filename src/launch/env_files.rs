//! Where a configuration's env files live and how their text is read.
//!
//! Relative paths resolve against the workspace root (as `EnvFileLoader.ts`), `..` included. A file
//! inside the project is read through the project. A file outside it (`../../.env.demo`), or one
//! whose path needs `${userHome}` / `${env:X}`, needs a shell probe: that happens only when a run
//! starts and in the editor ([`read_fresh`]), never while the IDE lists configurations or the tree
//! is drawn. The text read then is cached in storage (`envcache/<fnv>`), and the listing's script
//! writes use the cache ([`read_cached`]).

use openidea_plugin::{host, LogLevel, Project};

use crate::editor::relative_to_root;
use crate::model::RunConfig;
use crate::probe;
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::util::shell::Seg;
use crate::vars::{resolve, VarCtx};

const CACHE_PREFIX: &str = "envcache/";
/// Larger env files are not read (nor cached).
const MAX_BYTES: usize = 1 << 20;
pub const NOT_READ_YET: &str = "not read yet; start the config once from the tool window";

/// Where an env file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvLoc {
    /// Inside the project: the project-relative path (`/`-separated).
    Inside(String),
    /// Outside the project: the normalised absolute path.
    Outside(String),
    /// The path needs `${…}` values of the user's environment.
    Expand,
}

/// Drops `.` and empty segments and applies `..` (never above the root of an absolute path).
/// Pure string work: nothing is looked up on disk.
pub fn normalize(p: Platform, path: &str) -> String {
    let sep = if p.is_windows() { '\\' } else { '/' };
    let s: String = path.chars().map(|c| if c == '/' || c == '\\' { sep } else { c }).collect();
    let (prefix, rest): (String, &str) = if p.is_windows() {
        if let Some(unc) = s.strip_prefix("\\\\") {
            let mut parts = unc.splitn(3, '\\');
            let (server, share) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            (format!("\\\\{server}\\{share}\\"), parts.next().unwrap_or(""))
        } else if s.as_bytes().get(1) == Some(&b':') {
            (format!("{}\\", &s[..2]), s[2..].trim_start_matches('\\'))
        } else if let Some(r) = s.strip_prefix('\\') {
            ("\\".to_string(), r)
        } else {
            (String::new(), s.as_str())
        }
    } else if let Some(r) = s.strip_prefix('/') {
        ("/".to_string(), r)
    } else {
        (String::new(), s.as_str())
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split(sep) {
        match seg {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => {
                parts.pop();
            }
            // Above the root of an absolute path stays at the root.
            ".." if !prefix.is_empty() => {}
            x => parts.push(x),
        }
    }
    format!("{prefix}{}", parts.join(&sep.to_string()))
}

/// Where a literal (already expanded) path lies.
fn locate_path(path: &str, root: &str, p: Platform) -> EnvLoc {
    let abs = normalize(p, &p.join(root, path));
    match relative_to_root(p, &normalize(p, root), &abs) {
        Some(rel) if !rel.is_empty() => EnvLoc::Inside(rel.replace('\\', "/")),
        _ => EnvLoc::Outside(abs),
    }
}

/// Where the env file `raw` (as written in the configuration) lies, without probing.
pub fn locate(raw: &str, vars: &VarCtx, root: &str) -> EnvLoc {
    let mut path = String::new();
    for seg in resolve(raw, vars).0 {
        match seg {
            Seg::Lit(l) => path.push_str(&l),
            Seg::Env(_) => return EnvLoc::Expand,
        }
    }
    locate_path(&path, root, vars.platform)
}

/// The variables env-file paths of `cfg` resolve with.
pub fn vars_for(cfg: &RunConfig, root: &str) -> VarCtx {
    let p = platform::current();
    VarCtx { workspace_folder: root.to_string(), cwd: p.join(root, cfg.project_path()), platform: p }
}

/// `envcache/<fnv(root)>/`: the cache entries of one project.
pub fn cache_prefix(root: &str) -> String {
    format!("{CACHE_PREFIX}{}/", fnv1a64_hex(root))
}

/// The cache entry of an env file of a project (one per project, so a project's entries can be
/// evicted when no configuration of it refers to them any more).
pub fn cache_key(root: &str, raw: &str, loc: &EnvLoc) -> String {
    let id = match loc {
        EnvLoc::Outside(abs) => abs.clone(),
        // The expanded path is only known after a probe: keyed by what the configuration says.
        EnvLoc::Expand | EnvLoc::Inside(_) => format!("{root}\n{raw}"),
    };
    format!("{}{}", cache_prefix(root), fnv1a64_hex(&id))
}

/// The cache keys the env files of `configs` use (files inside the project are never cached).
pub fn referenced_keys(configs: &[RunConfig], root: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for cfg in configs {
        let vars = vars_for(cfg, root);
        for raw in cfg.env_files() {
            match locate(&raw, &vars, root) {
                EnvLoc::Inside(_) => {}
                loc => keys.push(cache_key(root, &raw, &loc)),
            }
        }
    }
    keys
}

/// Entries of the earlier layout (`envcache/<fnv>`, not scoped to a project): dropped once, so a
/// start reads such a file again.
pub fn drop_legacy_cache() {
    for k in host::storage::keys(CACHE_PREFIX).unwrap_or_default() {
        if !k[CACHE_PREFIX.len()..].contains('/') {
            let _ = host::storage::delete(&k);
        }
    }
}

/// The text of an env file without probing the machine (listing, tree, script writes): inside the
/// project through the project, otherwise the text the last start (or the editor) cached.
pub fn read_cached(project: &Project, raw: &str, vars: &VarCtx, root: &str) -> Result<String, String> {
    match locate(raw, vars, root) {
        EnvLoc::Inside(rel) => project.read_file(&rel).map_err(|e| e.to_string()),
        loc => host::storage::get(&cache_key(root, raw, &loc)).ok().flatten().ok_or_else(|| NOT_READ_YET.to_string()),
    }
}

/// Why [`read_fresh`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    /// The file does not exist (or cannot be read) rather than an error of the read itself.
    pub missing: bool,
    pub detail: String,
}

fn read_outside(project: &Project, abs: &str) -> Result<String, ReadError> {
    let text = probe::read_text(project, abs).ok_or_else(|| ReadError { missing: true, detail: format!("Not found or not readable at {abs}") })?;
    if text.len() > MAX_BYTES {
        return Err(ReadError { missing: false, detail: format!("{abs} is larger than 1 MiB") });
    }
    Ok(text)
}

fn read_inside(project: &Project, rel: &str, root: &str, p: Platform) -> Result<String, ReadError> {
    match project.read_file(rel) {
        Ok(text) => Ok(text),
        Err(openidea_plugin::Error::NotFound(_)) => Err(ReadError { missing: true, detail: format!("Not found at {}", p.join(root, rel)) }),
        Err(e) => Err(ReadError { missing: false, detail: e.to_string() }),
    }
}

/// `raw` with its `${…}` environment references replaced from `env` (the shell's environment).
fn expand(raw: &str, vars: &VarCtx, env: &[(String, String)]) -> Result<String, ReadError> {
    let mut path = String::new();
    for seg in resolve(raw, vars).0 {
        match seg {
            Seg::Lit(l) => path.push_str(&l),
            Seg::Env(name) => {
                let hit = env.iter().find(|(k, _)| if vars.platform.is_windows() { k.eq_ignore_ascii_case(&name) } else { *k == name });
                match hit.map(|(_, v)| v.as_str()).filter(|v| !v.is_empty()) {
                    Some(v) => path.push_str(v),
                    None => return Err(ReadError { missing: false, detail: format!("environment variable {name} is not set") }),
                }
            }
        }
    }
    Ok(path)
}

/// Reads an env file now, probing the machine for one outside the project or with `${…}` in its
/// path (`env` holds the shell's environment once probed), and refreshes its cache entry. Only for
/// a start (inside a task) and the editor.
pub fn read_fresh(project: &Project, raw: &str, vars: &VarCtx, root: &str, env: &mut Option<Vec<(String, String)>>) -> Result<String, ReadError> {
    let p = vars.platform;
    let loc = locate(raw, vars, root);
    let result = match &loc {
        EnvLoc::Inside(rel) => return read_inside(project, rel, root, p),
        EnvLoc::Outside(abs) => read_outside(project, abs),
        EnvLoc::Expand => {
            let env = env.get_or_insert_with(|| probe::env(project));
            expand(raw, vars, env).and_then(|path| match locate_path(&path, root, p) {
                EnvLoc::Inside(rel) => read_inside(project, &rel, root, p),
                EnvLoc::Outside(abs) => read_outside(project, &abs),
                EnvLoc::Expand => unreachable!("an expanded path has no ${{…}}"),
            })
        }
    };
    let key = cache_key(root, raw, &loc);
    let _ = match &result {
        Ok(text) => host::storage::set(&key, text),
        Err(_) => host::storage::delete(&key),
    };
    result
}

/// Before a run of `cfg` is written: reads the env files that need the machine (outside the
/// project, or `${…}` paths) under a task, so the launch script gets their current values.
pub fn prefetch(project: &Project, cfg: &RunConfig, root: &str) {
    let vars = vars_for(cfg, root);
    let files: Vec<String> = cfg.env_files().into_iter().filter(|f| !matches!(locate(f, &vars, root), EnvLoc::Inside(_))).collect();
    if files.is_empty() {
        return;
    }
    let _task = host::begin_task(&format!("Reading env files of {}", cfg.name()), false);
    let mut env = None;
    for file in files {
        if let Err(e) = read_fresh(project, &file, &vars, root, &mut env) {
            host::log(LogLevel::Warn, &format!("env file {file} skipped: {}", e.detail));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caps;
    use crate::launch::scripts::{execution_list, script_path};
    use crate::runs::controller;
    use crate::util::calls;
    use crate::util::platform::set_for_test;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::ProcessOutput;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn ctx(root: &str, p: Platform) -> VarCtx {
        VarCtx { workspace_folder: root.into(), cwd: root.into(), platform: p }
    }

    #[test]
    fn normalize_applies_dot_dot() {
        let m = Platform::Mac;
        assert_eq!(normalize(m, "/w/demo/app/../../.env.demo"), "/w/.env.demo");
        assert_eq!(normalize(m, "/w/./a//b/"), "/w/a/b");
        assert_eq!(normalize(m, "/w/../../x"), "/x");
        assert_eq!(normalize(m, "a/../../b"), "../b");
        let w = Platform::Windows;
        assert_eq!(normalize(w, "C:\\w\\demo\\app\\..\\..\\.env.demo"), "C:\\w\\.env.demo");
        assert_eq!(normalize(w, "C:/w/../../x"), "C:\\x");
        assert_eq!(normalize(w, "\\\\srv\\share\\a\\..\\b"), "\\\\srv\\share\\b");
    }

    #[test]
    fn locate_inside_outside_and_expand() {
        let m = ctx("/w/demo/app", Platform::Mac);
        assert_eq!(locate("../../.env.demo", &m, "/w/demo/app"), EnvLoc::Outside("/w/.env.demo".into()));
        assert_eq!(locate("../.env.demo", &m, "/w/demo/app"), EnvLoc::Outside("/w/demo/.env.demo".into()));
        assert_eq!(locate("sub/../.env", &m, "/w/demo/app"), EnvLoc::Inside(".env".into()));
        assert_eq!(locate("/w/demo/app/x.env", &m, "/w/demo/app"), EnvLoc::Inside("x.env".into()));
        assert_eq!(locate("${workspaceFolder}/../y.env", &m, "/w/demo/app"), EnvLoc::Outside("/w/demo/y.env".into()));
        assert_eq!(locate("${userHome}/.env", &m, "/w/demo/app"), EnvLoc::Expand);
        assert_eq!(locate("${env:CONF}/.env", &m, "/w/demo/app"), EnvLoc::Expand);
        let w = ctx("C:\\w\\demo\\app", Platform::Windows);
        assert_eq!(locate("..\\..\\.env.demo", &w, "C:\\w\\demo\\app"), EnvLoc::Outside("C:\\w\\.env.demo".into()));
        assert_eq!(locate("../../.env.demo", &w, "C:\\w\\demo\\app"), EnvLoc::Outside("C:\\w\\.env.demo".into()));
        assert_eq!(locate("c:/W/demo/app/sub/x.env", &w, "C:\\w\\demo\\app"), EnvLoc::Inside("sub/x.env".into()));
    }

    /// A project at `root` with one custom-command configuration `a` reading `env_files`; the
    /// platform shell answers `env` with `HOME=/home/u` and `cat`/`Get-Content` with the file text.
    fn demo(root: &str, p: Platform, env_files: &[&str]) -> (MockHost, Project, Rc<RefCell<Vec<String>>>) {
        let host = MockHost::install().with_capabilities(&["process:sh", "process:powershell", "project.read", "project.write", "events", "storage"]);
        host.set_project_root(Some(root));
        caps::set(&["process:sh".to_string(), "process:powershell".to_string()]);
        set_for_test(p);
        let cfg = json!({"id":"a","name":"Demo","type":"custom-command","projectPath":"","workspaceFolder":"app","env":{},"programArgs":"","vmArgs":"",
            "envFiles": env_files, "typeOptions":{"command":"env","cwd":"","shell":"default","interactive":false}});
        host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":[cfg]}).to_string());
        let scripts = Rc::new(RefCell::new(Vec::new()));
        let seen = scripts.clone();
        host.on_process(p.shell_program(), move |args, _| {
            let script = args.last().cloned().unwrap_or_default();
            seen.borrow_mut().push(script.clone());
            let stdout = if script == "env" || script.starts_with("Get-ChildItem env:") {
                "HOME=/home/u\nUSERPROFILE=C:\\Users\\u\n"
            } else if script.contains(".env.demo") || script.contains("/home/u/.env") || script.contains("C:\\Users\\u\\.env") {
                "DEMO=on\n"
            } else {
                return Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: "no such file".into() });
            };
            Ok(ProcessOutput { status: Some(0), stdout: stdout.into(), stderr: String::new() })
        });
        let project = host.invocation().project().expect("project");
        (host, project, scripts)
    }

    fn script(root: &str, p: Platform) -> String {
        host::fs::read_file(&script_path(root, "rcm-a", p).unwrap()).unwrap()
    }

    fn logs(host: &MockHost) -> Vec<String> {
        host.logs().into_iter().map(|(_, m)| m).collect()
    }

    #[test]
    fn outside_env_file_is_read_at_start_and_cached_for_the_listing() {
        let root = "/w/demo/app";
        let (host, project, scripts) = demo(root, Platform::Mac, &["../../.env.demo"]);
        calls::reset();
        let listed = execution_list(&project);
        crate::view::push_tree(&project);
        assert_eq!(calls::count("run_command"), 0, "listing and tree never probe");
        assert!(!script(root, Platform::Mac).contains("DEMO"));
        assert!(logs(&host).iter().any(|m| m.contains("../../.env.demo") && m.contains(NOT_READ_YET)), "{:?}", logs(&host));
        host.set_execution_configurations(listed);

        controller::start(&project, "a").unwrap();
        assert_eq!(*scripts.borrow(), ["cat -- '/w/.env.demo'"]);
        assert!(script(root, Platform::Mac).contains("export DEMO='on'"), "{}", script(root, Platform::Mac));
        assert!(host.tasks().iter().any(|t| t.title.contains("env files") && t.ended));

        calls::reset();
        execution_list(&project);
        assert_eq!(calls::count("run_command"), 0);
        assert!(script(root, Platform::Mac).contains("export DEMO='on'"), "the listing uses the cache");
    }

    #[test]
    fn outside_env_file_on_windows() {
        let root = "C:\\w\\demo\\app";
        let (host, project, scripts) = demo(root, Platform::Windows, &["..\\..\\.env.demo"]);
        host.set_execution_configurations(execution_list(&project));
        controller::start(&project, "a").unwrap();
        assert_eq!(*scripts.borrow(), ["Get-Content -Raw -LiteralPath 'C:\\w\\.env.demo' -ErrorAction Stop"]);
        assert!(script(root, Platform::Windows).contains("$env:DEMO = 'on'"));
        calls::reset();
        execution_list(&project);
        assert_eq!(calls::count("run_command"), 0);
        assert!(script(root, Platform::Windows).contains("$env:DEMO = 'on'"));
    }

    #[test]
    fn user_home_env_file_is_expanded_at_start_only() {
        for (p, root) in [(Platform::Mac, "/w/demo/app"), (Platform::Windows, "C:\\w\\demo\\app")] {
            let (host, project, scripts) = demo(root, p, &["${userHome}/.env"]);
            calls::reset();
            host.set_execution_configurations(execution_list(&project));
            assert_eq!(calls::count("run_command"), 0);
            assert!(!script(root, p).contains("DEMO"));
            controller::start(&project, "a").unwrap();
            assert_eq!(scripts.borrow().len(), 2, "one env probe, one read: {:?}", scripts.borrow());
            assert!(script(root, p).contains("DEMO"), "{p:?}");
            calls::reset();
            execution_list(&project);
            assert_eq!(calls::count("run_command"), 0);
            assert!(script(root, p).contains("DEMO"), "cached for the listing ({p:?})");
        }
    }

    #[test]
    fn a_vanished_outside_file_is_dropped_from_the_cache() {
        let root = "/w/demo/app";
        let (_host, project, _) = demo(root, Platform::Mac, &["../gone.env"]);
        let vars = ctx(root, Platform::Mac);
        let key = cache_key(root, "../gone.env", &EnvLoc::Outside("/w/demo/gone.env".into()));
        host::storage::set(&key, "OLD=1\n").unwrap();
        assert_eq!(read_cached(&project, "../gone.env", &vars, root).unwrap(), "OLD=1\n");
        let err = read_fresh(&project, "../gone.env", &vars, root, &mut None).unwrap_err();
        assert!(err.missing && err.detail.contains("/w/demo/gone.env"), "{err:?}");
        assert_eq!(read_cached(&project, "../gone.env", &vars, root).unwrap_err(), NOT_READ_YET);
    }
}
