//! Gradle / Maven installs (`detectBuildTools.ts`): Maven from the IDE's SDKs (else `MAVEN_HOME`,
//! `M2_HOME`, `which mvn`), Gradle from the wrapper cache `~/.gradle/wrapper/dists` (the IDE has no
//! Gradle SDK kind; a project's own wrapper is `gradleCommand`).

use openidea_plugin::Project;

use super::jdks::{env_var, has_bin, home_from_bin, push_unique, real_path, sdk_home};
use crate::probe;
use crate::util::platform::{self, Platform};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildTools {
    pub gradle_installs: Vec<String>,
    pub maven_installs: Vec<String>,
}

fn sdk_homes(project: &Project, kind: &str, p: Platform) -> Vec<String> {
    let mut sdks = probe::sdks(project, kind);
    sdks.sort_by_key(|s| !s.active);
    let mut out = Vec::new();
    for s in &sdks {
        push_unique(&mut out, sdk_home(s), p);
    }
    out
}

fn maven_binaries(p: Platform) -> &'static [&'static str] {
    if p.is_windows() { &["mvn.cmd", "mvn.bat", "mvn"] } else { &["mvn"] }
}

fn maven_installs(project: &Project, env: &[(String, String)], p: Platform) -> Vec<String> {
    let from_ide = sdk_homes(project, "maven", p);
    if !from_ide.is_empty() {
        return from_ide;
    }
    let mut candidates = Vec::new();
    for var in ["MAVEN_HOME", "M2_HOME"] {
        if let Some(v) = env_var(env, var, p) {
            push_unique(&mut candidates, v.to_string(), p);
        }
    }
    if let Some(mvn) = probe::which(project, "mvn") {
        if let Some(home) = home_from_bin(&real_path(project, &mvn)) {
            push_unique(&mut candidates, home, p);
        }
    }
    candidates.into_iter().filter(|h| has_bin(project, h, maven_binaries(p))).collect()
}

/// `scanGradleWrapperDists`: `<dists>/<distName>/<hash>/gradle-<version>` directories.
fn wrapper_dists(project: &Project, home: &str, p: Platform) -> Vec<String> {
    let dists = p.join(home, ".gradle/wrapper/dists");
    let mut out = Vec::new();
    for dist in probe::list_dir(project, &dists) {
        let dist_dir = p.join(&dists, &dist);
        for hash in probe::list_dir(project, &dist_dir) {
            let hash_dir = p.join(&dist_dir, &hash);
            for inner in probe::list_dir(project, &hash_dir) {
                let is_install = inner.strip_prefix("gradle-").is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit())) && !inner.contains(".zip");
                if is_install {
                    out.push(p.join(&hash_dir, &inner));
                }
            }
        }
    }
    out
}

pub fn detect_build_tools(project: &Project, env: &[(String, String)]) -> BuildTools {
    let p = platform::current();
    let mut gradle = Vec::new();
    if let Some(home) = env_var(env, p.home_var(), p) {
        for d in wrapper_dists(project, home, p) {
            push_unique(&mut gradle, d, p);
        }
    }
    BuildTools { gradle_installs: gradle, maven_installs: maven_installs(project, env, p) }
}
