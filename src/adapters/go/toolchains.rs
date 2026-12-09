//! Go installations: the IDE's SDKs (`probe::sdks("go")`), else the probes of `detectGos.ts`
//! (`$GOROOT`, `go` on `PATH`, gvm / asdf / mise / goenv, the fixed install locations); versions
//! from the SDK or `go version` (`probeGoVersion.ts`).
//!
//! An installation is named by its root, the directory whose `bin/` holds `go`
//! (`goPath` of the configuration, the `path` of the context entries).

use std::sync::LazyLock;

use openidea_plugin::{host, LogLevel, Project, SdkInfo};
use regex::Regex;
use serde_json::{json, Value};

use crate::adapters::java_shared::fs::{base_name, parent};
use crate::adapters::java_shared::jdks::{env_var, real_path};
use crate::probe;
use crate::util::platform::{self, Platform};

/// `GoInstall`: an installation and, once known, its version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoInstall {
    pub path: String,
    pub version: Option<String>,
}

impl GoInstall {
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

/// `probeGoVersion`: `go version go1.22.3 darwin/arm64` -> `1.22.3`.
pub fn parse_go_version(text: &str) -> Option<String> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"go version go(\d+\.\d+(?:\.\d+)?)").expect("regex"));
    VERSION.captures(text).map(|c| c[1].to_string())
}

/// A version the IDE reports (`1.22.3`, `go1.22.3`, `Go 1.22.3`).
fn sdk_version(sdk: &SdkInfo) -> Option<String> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:go\s*)?(\d+\.\d+(?:\.\d+)?)").expect("regex"));
    VERSION.captures(sdk.version.as_deref()?.trim()).map(|c| c[1].to_string())
}

/// `<root>/bin/go` (Windows `go.exe`): the executable of an installation.
pub fn go_bin(root: &str, p: Platform) -> String {
    p.join(root.trim_end_matches(['/', '\\']), &format!("bin/{}", p.tool("go")))
}

/// `goHomeFromBin`: the installation root of a `go` executable; `go.exe` may sit in the root on Windows.
pub fn go_home_from_bin(bin: &str, p: Platform) -> Option<String> {
    let dir = parent(bin)?;
    if base_name(&dir).eq_ignore_ascii_case("bin") {
        return parent(&dir);
    }
    (p.is_windows() && base_name(bin).eq_ignore_ascii_case("go.exe")).then_some(dir)
}

fn same(a: &str, b: &str, p: Platform) -> bool {
    let n = |s: &str| {
        let s = s.trim_end_matches(['/', '\\']).replace('\\', "/");
        if p.is_windows() { s.to_lowercase() } else { s }
    };
    n(a) == n(b)
}

fn push_unique(out: &mut Vec<GoInstall>, path: String, version: Option<String>, p: Platform) {
    if path.is_empty() {
        return;
    }
    match out.iter_mut().find(|g| same(&g.path, &path, p)) {
        Some(existing) => {
            if existing.version.is_none() {
                existing.version = version;
            }
        }
        None => out.push(GoInstall { path, version }),
    }
}

/// The name of an SDK of the IDE: its `home`, else its `path` (an executable is walked up).
fn name_of_sdk(sdk: &SdkInfo, p: Platform) -> String {
    if let Some(home) = sdk.home.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        return home.to_string();
    }
    let path = sdk.path.trim();
    let exe = base_name(path).eq_ignore_ascii_case(&p.tool("go"));
    if exe { go_home_from_bin(path, p).unwrap_or_else(|| path.to_string()) } else { path.to_string() }
}

/// Whether `<root>/bin` holds the `go` executable (`isValidGoInstall`).
fn is_valid_install(project: &Project, root: &str, p: Platform) -> bool {
    let tool = p.tool("go");
    probe::list_dir(project, &p.join(root, "bin")).iter().any(|n| if p.is_windows() { n.eq_ignore_ascii_case(&tool) } else { *n == tool })
}

/// The fixed install locations of `detectGos.ts`.
fn fixed_locations(p: Platform, home: Option<&str>, env: &[(String, String)]) -> Vec<String> {
    match p {
        Platform::Mac => vec!["/usr/local/go".into(), "/opt/homebrew/opt/go/libexec".into(), "/usr/local/opt/go/libexec".into()],
        Platform::Linux => vec!["/usr/local/go".into(), "/usr/lib/go".into()],
        Platform::Windows => {
            let mut out = vec!["C:\\Go".to_string(), "C:\\Program Files\\Go".to_string()];
            if let Some(local) = env_var(env, "LOCALAPPDATA", p) {
                out.push(p.join(local, "Programs/go"));
            }
            if let Some(home) = home {
                out.push(p.join(home, "scoop/apps/go/current"));
            }
            out.push("C:\\ProgramData\\chocolatey\\lib\\golang\\tools\\go".into());
            out
        }
    }
}

/// `detectGos`, for when the IDE gives no SDKs (`build.read` denied).
fn probe_installs(project: &Project, p: Platform) -> Vec<GoInstall> {
    let env = probe::env(project);
    let home = probe::home(project);
    let mut candidates: Vec<String> = Vec::new();
    if let Some(root) = env_var(&env, "GOROOT", p) {
        candidates.push(root.to_string());
    }
    if let Some(bin) = probe::which(project, "go") {
        if let Some(root) = go_home_from_bin(&real_path(project, &bin), p) {
            candidates.push(root);
        }
    }
    if let Some(home) = home.as_deref() {
        for rel in [".gvm/gos", ".asdf/installs/go", ".local/share/mise/installs/go", ".goenv/versions"] {
            let dir = p.join(home, rel);
            candidates.extend(probe::list_dir(project, &dir).into_iter().map(|e| p.join(&dir, &e)));
        }
    }
    candidates.extend(fixed_locations(p, home.as_deref(), &env));
    let mut out: Vec<GoInstall> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for c in candidates {
        if c.is_empty() || !is_valid_install(project, &c, p) {
            continue;
        }
        let real = real_path(project, &c);
        if seen.iter().any(|s| same(s, &real, p)) {
            continue;
        }
        seen.push(real);
        out.push(GoInstall { path: c, version: None });
    }
    out
}

/// The Go installations of the machine, best first: the IDE's Go SDKs (the active one first);
/// when the IDE gives none: the probes of `detectGos.ts`. Versions the IDE knows are included.
pub fn detect_gos(project: &Project) -> Vec<GoInstall> {
    let p = platform::current();
    let mut sdks = probe::sdks(project, "go");
    sdks.sort_by_key(|s| !s.active);
    let mut out: Vec<GoInstall> = Vec::new();
    for sdk in &sdks {
        push_unique(&mut out, name_of_sdk(sdk, p), sdk_version(sdk), p);
    }
    if sdks.is_empty() {
        out = probe_installs(project, p);
    }
    host::log(LogLevel::Debug, &format!("go: {} installation(s) detected", out.len()));
    out
}

/// Version probes stop once this much time is spent (a hung shim must not use up the task's budget).
pub const PROBE_BUDGET_MS: u64 = 20_000;

/// Fills in `version` by running `<go> version` for the entries without one; the remaining ones
/// are left blank once [`PROBE_BUDGET_MS`] is spent.
pub fn probe_versions(project: &Project, found: &[GoInstall]) -> Vec<GoInstall> {
    let p = platform::current();
    let task = host::begin_task("Detecting Go versions", false);
    let total = found.len() as u32;
    let started = crate::runs::state::now_ms();
    found
        .iter()
        .enumerate()
        .map(|(i, go)| {
            task.report(i as u32, Some(total), Some(&go.path));
            let spent = crate::runs::state::now_ms().saturating_sub(started) >= PROBE_BUDGET_MS;
            let version = go.version.clone().or_else(|| if spent { None } else { probe::tool_version(project, &go_bin(&go.path, p), "version").and_then(|l| parse_go_version(&l)) });
            GoInstall { path: go.path.clone(), version }
        })
        .collect()
}
