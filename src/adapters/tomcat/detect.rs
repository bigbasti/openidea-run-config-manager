//! `detectTomcat.ts`: Tomcat installs (outside the project, through `probe`) and the deployable
//! artifacts of a project (`build/libs`, `build/exploded`, `target`).

use std::sync::LazyLock;

use openidea_plugin::{FileKind, Project};
use regex::Regex;
use serde_json::{json, Value};

use crate::adapters::java_shared::fs::Fs;
use crate::adapters::java_shared::jdks::{env_var, home_from_bin, push_unique, real_path};
use crate::probe;
use crate::util::platform::Platform;

static BREW_FORMULA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^tomcat(?:@\d+)?$").expect("regex"));

/// The directories whose children are candidate installs (`scanVersionManagerDirs`, the
/// extension's own `~/.rcm/tomcats`), for the platform.
fn child_containers(env: &[(String, String)], home: Option<&str>, p: Platform) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(h) = home {
        out.push(p.join(h, ".sdkman/candidates/tomcat"));
        out.push(p.join(h, ".asdf/installs/tomcat"));
    }
    // rcmInstallDir(): %LOCALAPPDATA%\rcm on Windows, ~/.rcm elsewhere.
    let rcm = if p.is_windows() {
        env_var(env, "LOCALAPPDATA", p).map(str::to_string).or_else(|| home.map(|h| p.join(h, "AppData/Local"))).map(|b| p.join(&b, "rcm"))
    } else {
        home.map(|h| p.join(h, ".rcm"))
    };
    if let Some(r) = rcm {
        out.push(p.join(&r, "tomcats"));
    }
    out
}

/// `scanFixedRoots`: directories whose children named like `*tomcat*` are candidates.
fn fixed_roots(home: Option<&str>, p: Platform) -> Vec<String> {
    let mut roots: Vec<String> = if p.is_windows() {
        ["C:\\Program Files\\Apache Software Foundation", "C:\\Program Files (x86)\\Apache Software Foundation", "C:\\apache-tomcat"].map(String::from).to_vec()
    } else {
        ["/opt", "/usr/share", "/usr/lib", "/var/lib", "/snap"].map(String::from).to_vec()
    };
    if let Some(h) = home {
        roots.push(h.to_string());
    }
    roots
}

/// `looksLikeTomcat`: `conf/server.xml` and `bin/catalina.sh` or `bin/catalina.bat`.
fn looks_like_tomcat(project: &Project, dir: &str, p: Platform) -> bool {
    let conf = probe::list_dir(project, &p.join(dir, "conf"));
    if !conf.iter().any(|n| n == "server.xml") {
        return false;
    }
    let bin = probe::list_dir(project, &p.join(dir, "bin"));
    bin.iter().any(|n| n == "catalina.sh" || n == "catalina.bat")
}

/// `detectTomcatInstalls`: `CATALINA_HOME` / `TOMCAT_HOME`, `catalina` on `PATH`, sdkman / asdf,
/// `~/.rcm/tomcats`, Homebrew (macOS), the fixed roots of the platform; validated and deduplicated
/// by their real path (the first spelling is kept).
pub fn detect_tomcat_installs(project: &Project, env: &[(String, String)], p: Platform) -> Vec<String> {
    let home = probe::home_in(env, p);
    let home = home.as_deref();
    let mut found: Vec<String> = Vec::new();
    for var in ["CATALINA_HOME", "TOMCAT_HOME"] {
        if let Some(v) = env_var(env, var, p) {
            found.push(v.to_string());
        }
    }
    let catalina = if p.is_windows() { "catalina.bat" } else { "catalina.sh" };
    if let Some(bin) = probe::which(project, catalina) {
        if let Some(h) = home_from_bin(&real_path(project, &bin)) {
            found.push(h);
        }
    }
    for dir in child_containers(env, home, p) {
        for name in probe::list_dir(project, &dir) {
            found.push(p.join(&dir, &name));
        }
    }
    if p == Platform::Mac {
        for prefix in ["/opt/homebrew/opt", "/usr/local/opt"] {
            for name in probe::list_dir(project, prefix) {
                if BREW_FORMULA.is_match(&name) {
                    found.push(p.join(prefix, &format!("{name}/libexec")));
                }
            }
        }
    }
    for root in fixed_roots(home, p) {
        for name in probe::list_dir(project, &root) {
            if name.to_ascii_lowercase().contains("tomcat") {
                found.push(p.join(&root, &name));
            }
        }
    }
    let mut seen_real: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for c in found {
        if c.is_empty() || !looks_like_tomcat(project, &c, p) {
            continue;
        }
        let real = real_path(project, &c);
        let before = seen_real.len();
        push_unique(&mut seen_real, real, p);
        if seen_real.len() > before {
            out.push(c);
        }
    }
    out
}

/// `ArtifactCandidate`: a WAR file or an exploded web app (a directory with `WEB-INF`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub path: String,
    /// `war` or `exploded`.
    pub kind: &'static str,
    pub label: String,
    /// Milliseconds since the epoch (0 when unknown).
    pub mtime: u64,
}

impl Artifact {
    pub fn to_json(&self) -> Value {
        json!({"path": self.path, "kind": self.kind, "label": self.label, "mtime": self.mtime})
    }
}

fn stat(fs: &Fs, abs: &str) -> Option<(bool, u64)> {
    let rel = fs.rel(abs)?;
    let s = fs.project.stat(&rel).ok()?;
    Some((s.kind == FileKind::Directory, s.modified.unwrap_or(0).saturating_mul(1000)))
}

/// `findTomcatArtifacts`: the WARs and exploded web apps of `build/libs`, `build/exploded` and
/// `target` under `folder` (inside the project), newest first, then by label.
pub fn find_tomcat_artifacts(fs: &Fs, folder: &str) -> Vec<Artifact> {
    let mut out: Vec<Artifact> = Vec::new();
    for sub in ["build/libs", "build/exploded", "target"] {
        let dir = fs.child(folder, sub);
        if fs.rel(&dir).is_none() || !fs.exists(&dir) {
            continue;
        }
        // Build output is usually excluded from the index, so the listing comes from the shell.
        for name in probe::list_dir(fs.project, &dir) {
            let full = fs.child(&dir, &name);
            let Some((is_dir, mtime)) = stat(fs, &full) else { continue };
            let candidate = if !is_dir && name.ends_with(".war") {
                Some(Artifact { label: format!("{name} (war)"), path: full, kind: "war", mtime })
            } else if is_dir {
                stat(fs, &fs.child(&full, "WEB-INF")).map(|(_, mtime)| Artifact { label: format!("{name} (exploded)"), path: full, kind: "exploded", mtime })
            } else {
                None
            };
            let Some(c) = candidate else { continue };
            match out.iter_mut().find(|o| o.path == c.path) {
                Some(existing) if existing.kind == "war" && c.kind == "exploded" => *existing = c,
                Some(_) => {}
                None => out.push(c),
            }
        }
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())).then_with(|| a.label.cmp(&b.label)));
    out
}
