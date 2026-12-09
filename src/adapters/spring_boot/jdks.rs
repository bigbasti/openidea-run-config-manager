//! JDK installs: the IDE's SDKs (`probe::sdks("jdk")`), else the PATH probe of `detectJdks.ts`
//! (`JAVA_HOME`, `JDK_HOME`, `which java`, macOS `java_home -V`); versions from `release` / `java -version`.

use std::sync::LazyLock;

use openidea_plugin::Project;
use regex::Regex;
use serde_json::{json, Value};

use super::detect::parent;
use crate::probe;
use crate::util::platform::{self, Platform};

/// `JdkInfo` of `detectJdks.ts`: an install directory (it holds `bin/java`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JdkInfo {
    pub path: String,
    pub version: Option<String>,
    pub vendor: Option<String>,
}

impl JdkInfo {
    pub fn path_only(&self) -> Value {
        json!({"path": self.path})
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.path_only();
        if let Some(x) = &self.version {
            v["version"] = json!(x);
        }
        if let Some(x) = &self.vendor {
            v["vendor"] = json!(x);
        }
        v
    }
}

/// `<home>` of `<home>/bin/<tool>` (the TS `installHomeFromBin`).
pub fn home_from_bin(bin: &str) -> Option<String> {
    let dir = parent(bin)?;
    if !super::detect::base_name(&dir).eq_ignore_ascii_case("bin") {
        return None;
    }
    parent(&dir)
}

/// The SDK's install directory: its `home`, else its `path` (a `…/bin/java` path is walked up).
pub fn sdk_home(sdk: &openidea_plugin::SdkInfo) -> String {
    if let Some(h) = sdk.home.as_deref().filter(|h| !h.is_empty()) {
        return h.to_string();
    }
    let base = super::detect::base_name(&sdk.path).to_ascii_lowercase();
    if ["java", "java.exe", "mvn", "mvn.cmd", "gradle", "gradle.bat"].contains(&base.as_str()) {
        if let Some(h) = home_from_bin(&sdk.path) {
            return h;
        }
    }
    sdk.path.clone()
}

fn same(a: &str, b: &str, p: Platform) -> bool {
    let n = |s: &str| s.trim_end_matches(['/', '\\']).to_string();
    if p.is_windows() { n(a).eq_ignore_ascii_case(&n(b)) } else { n(a) == n(b) }
}

pub fn push_unique(out: &mut Vec<String>, path: String, p: Platform) {
    if !path.is_empty() && !out.iter().any(|o| same(o, &path, p)) {
        out.push(path);
    }
}

/// The target of a symlinked binary (Unix `readlink -f`; Windows paths are taken as they are).
pub fn real_path(project: &Project, path: &str) -> String {
    if platform::current().is_windows() {
        return path.to_string();
    }
    probe::run(project, "readlink", &["-f", path])
        .ok()
        .filter(|o| o.status == Some(0))
        .and_then(|o| o.stdout.lines().next().map(|l| l.trim().to_string()))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| path.to_string())
}

/// Whether `<home>/bin` holds one of `names`.
pub fn has_bin(project: &Project, home: &str, names: &[&str]) -> bool {
    let p = platform::current();
    let entries = probe::list_dir(project, &p.join(home, "bin"));
    names.iter().any(|n| entries.iter().any(|e| e == n))
}

pub fn env_var<'a>(env: &'a [(String, String)], name: &str, p: Platform) -> Option<&'a str> {
    env.iter()
        .find(|(k, _)| if p.is_windows() { k.eq_ignore_ascii_case(name) } else { k == name })
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

static JAVA_HOME_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/[^\t\n]*?Home)\s*$").expect("regex"));

/// The JDKs the IDE knows (active first), else those the PATH probe finds.
pub fn detect_jdks(project: &Project, env: &[(String, String)]) -> Vec<JdkInfo> {
    let p = platform::current();
    let mut sdks = probe::sdks(project, "jdk");
    sdks.sort_by_key(|s| !s.active);
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<JdkInfo> = Vec::new();
    for sdk in &sdks {
        let home = sdk_home(sdk);
        if !home.is_empty() && !seen.iter().any(|s| same(s, &home, p)) {
            seen.push(home.clone());
            out.push(JdkInfo { path: home, version: sdk.version.clone().filter(|v| !v.is_empty()), vendor: None });
        }
    }
    if !out.is_empty() {
        return out;
    }
    // No IDE SDKs (or `build.read` denied): JAVA_HOME / JDK_HOME, `which java`, macOS java_home.
    let mut candidates: Vec<String> = Vec::new();
    for var in ["JAVA_HOME", "JDK_HOME"] {
        if let Some(v) = env_var(env, var, p) {
            push_unique(&mut candidates, v.to_string(), p);
        }
    }
    if let Some(java) = probe::which(project, "java") {
        if let Some(home) = home_from_bin(&real_path(project, &java)) {
            push_unique(&mut candidates, home, p);
        }
    }
    if p == Platform::Mac {
        if let Ok(o) = probe::run(project, "/usr/libexec/java_home", &["-V"]) {
            for line in probe::combined(&o).lines() {
                if let Some(c) = JAVA_HOME_LINE.captures(line) {
                    push_unique(&mut candidates, c[1].to_string(), p);
                }
            }
        }
    }
    let java = p.tool("java");
    candidates
        .into_iter()
        .filter(|home| has_bin(project, home, &[java.as_str()]))
        .map(|path| JdkInfo { path, ..Default::default() })
        .collect()
}

/// Fills in the versions the IDE did not give: the `release` file, else `java -version`.
pub fn probe_versions(project: &Project, jdks: &[JdkInfo]) -> Vec<JdkInfo> {
    let p = platform::current();
    jdks.iter()
        .map(|j| {
            if j.version.is_some() {
                return j.clone();
            }
            let (mut version, mut vendor) = probe::read_text(project, &p.join(&j.path, "release")).map(|t| parse_release(&t)).unwrap_or((None, None));
            if version.is_none() {
                let java = p.join(&j.path, &format!("bin/{}", p.tool("java")));
                if let Ok(o) = probe::run(project, &java, &["-version"]) {
                    (version, vendor) = parse_java_version(&probe::combined(&o));
                }
            }
            JdkInfo { path: j.path.clone(), version, vendor }
        })
        .collect()
}

fn release_prop(text: &str, key: &str) -> Option<String> {
    let re = Regex::new(&format!(r#"(?m)^{key}=(?:"([^"]*)"|([^\r\n]*))"#)).expect("regex");
    let c = re.captures(text)?;
    let v = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str()).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// `readReleaseFile`: `JAVA_VERSION` and `IMPLEMENTOR` of a JDK's `release` file.
pub fn parse_release(text: &str) -> (Option<String>, Option<String>) {
    (release_prop(text, "JAVA_VERSION"), release_prop(text, "IMPLEMENTOR"))
}

static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)version\s+"([^"]+)""#).expect("regex"));
static VENDOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(Temurin|Zulu|GraalVM|Corretto|Microsoft|Liberica|SapMachine|Oracle)").expect("regex"));

/// `parseJavaVersionStderr`: version and vendor of `java -version` output.
pub fn parse_java_version(text: &str) -> (Option<String>, Option<String>) {
    let version = VERSION.captures(text).map(|c| c[1].to_string());
    let vendor = match VENDOR.captures(text) {
        Some(c) => {
            let raw = &c[1];
            let mut cs = raw.chars();
            cs.next().map(|f| f.to_uppercase().chain(cs.flat_map(char::to_lowercase)).collect::<String>())
        }
        None if text.to_lowercase().contains("openjdk") => Some("OpenJDK".to_string()),
        None => None,
    };
    (version, vendor)
}
