//! Project-file detection of `detectSpringBoot.ts`, `findBuildRoot.ts`, `detectDevTools.ts`,
//! `detectCustomLogback.ts`, `readServerPort.ts`, `suggestClasspath.ts` and the Spring Boot part of
//! `services/detectProjectPort.ts`.
//!
//! Paths are absolute (the TS code works on `fsPath`s). Inside the project they are read through
//! `Project`; ancestors above the project root (a Maven reactor or Gradle root the project is a
//! module of) through `probe`, i.e. the platform shell.

use std::sync::LazyLock;

use openidea_plugin::Project;
use regex::Regex;

use crate::editor::relative_to_root;
use crate::probe;
use crate::util::platform::{self, Platform};

/// File access by absolute path: inside the project through `Project`, outside through `probe`.
pub struct Fs<'a> {
    pub project: &'a Project,
    pub root: String,
    pub platform: Platform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildTool {
    Maven,
    Gradle,
}

impl BuildTool {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildTool::Maven => "maven",
            BuildTool::Gradle => "gradle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpringBootInfo {
    pub build_tool: BuildTool,
    pub has_spring_boot_application: bool,
}

/// The parent directory of an absolute path (`None` at the filesystem root).
pub fn parent(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let (head, _) = trimmed.rsplit_once(['/', '\\'])?;
    if head.is_empty() {
        return Some("/".to_string());
    }
    // `C:` alone is not a directory: keep its separator.
    if head.len() == 2 && head.as_bytes()[1] == b':' {
        return Some(format!("{head}\\"));
    }
    Some(head.to_string())
}

/// The last segment of a path.
pub fn base_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("")
}

/// Segments named like build output or tool state, skipped by every walk.
pub const EXCLUDE_DIRS: [&str; 10] = ["node_modules", "target", "build", "out", ".gradle", ".idea", ".vscode", ".git", "dist", "bin"];

impl<'a> Fs<'a> {
    pub fn new(project: &'a Project) -> Fs<'a> {
        Fs { project, root: project.root().unwrap_or_default(), platform: platform::current() }
    }

    /// Absolute path of a project-relative one (`/`-separated, `""` is the root).
    pub fn abs(&self, rel: &str) -> String {
        self.platform.join(&self.root, rel)
    }

    /// Project-relative path (`/`) of an absolute one inside the project.
    pub fn rel(&self, abs: &str) -> Option<String> {
        relative_to_root(self.platform, &self.root, abs)
    }

    pub fn child(&self, dir: &str, name: &str) -> String {
        self.platform.join(dir, name)
    }

    pub fn exists(&self, abs: &str) -> bool {
        match self.rel(abs) {
            Some(rel) if rel.is_empty() => true,
            Some(rel) => self.project.exists(&rel).unwrap_or(false),
            None => match parent(abs) {
                Some(dir) => probe::list_dir(self.project, &dir).iter().any(|n| n == base_name(abs)),
                None => false,
            },
        }
    }

    /// Whether `dir` holds any of `names` (one listing for a directory outside the project).
    pub fn has_any(&self, dir: &str, names: &[&str]) -> bool {
        if self.rel(dir).is_some() {
            return names.iter().any(|n| self.exists(&self.child(dir, n)));
        }
        let entries = probe::list_dir(self.project, dir);
        names.iter().any(|n| entries.iter().any(|e| e == n))
    }

    pub fn read(&self, abs: &str) -> Option<String> {
        match self.rel(abs) {
            Some(rel) => self.project.read_file(&rel).ok(),
            None => probe::read_text(self.project, abs),
        }
    }

    pub fn read_in(&self, dir: &str, name: &str) -> Option<String> {
        self.read(&self.child(dir, name))
    }

    /// Project files under `folder_abs` matching `tail_glob` (`**/src/main/java/**`), as paths
    /// relative to `folder_abs` (`/`-separated), sorted. Files the index ignores are not listed.
    pub fn find(&self, folder_abs: &str, tail_glob: &str, limit: u32) -> Vec<String> {
        let Some(folder) = self.rel(folder_abs) else { return Vec::new() };
        let glob = if folder.is_empty() { tail_glob.to_string() } else { format!("{folder}/{tail_glob}") };
        #[cfg(test)]
        crate::util::calls::hit("find_files");
        let mut out: Vec<String> = self
            .project
            .find_files(&glob, limit)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|abs| {
                let rel = self.rel(&abs)?;
                if folder.is_empty() {
                    return Some(rel);
                }
                rel.strip_prefix(&format!("{folder}/")).map(str::to_string)
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

static SPRING_BUILD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)spring-boot-starter|spring-boot-maven-plugin|org\.springframework\.boot"));

/// `readSpringBootInfo`: `None` when the folder is no Maven / Gradle build at all.
pub fn read_spring_boot_info(fs: &Fs, folder: &str) -> Option<SpringBootInfo> {
    let has_pom = fs.exists(&fs.child(folder, "pom.xml"));
    let has_kts = fs.exists(&fs.child(folder, "build.gradle.kts"));
    let has_gradle = fs.exists(&fs.child(folder, "build.gradle")) || has_kts;
    if !has_pom && !has_gradle {
        return None;
    }
    let build_tool = if has_pom { BuildTool::Maven } else { BuildTool::Gradle };
    let build_file = if has_pom {
        "pom.xml"
    } else if has_kts {
        "build.gradle.kts"
    } else {
        "build.gradle"
    };
    let text = fs.read_in(folder, build_file).unwrap_or_default();
    let has_spring_boot_application = SPRING_BUILD.is_match(&text) || find_spring_boot_annotation(fs, folder);
    Some(SpringBootInfo { build_tool, has_spring_boot_application })
}

/// `findSpringBootAnnotation`: `.java` / `.kt` files at most three directories below
/// `src/main/java` or `src/main/kotlin` mention `@SpringBootApplication`.
fn find_spring_boot_annotation(fs: &Fs, folder: &str) -> bool {
    for src in ["src/main/java", "src/main/kotlin"] {
        let root = fs.child(folder, src);
        for rel in fs.find(&root, "**", 5000) {
            if rel.split('/').count() > 4 || !(rel.ends_with(".java") || rel.ends_with(".kt")) {
                continue;
            }
            if fs.read(&fs.child(&root, &rel)).is_some_and(|t| t.contains("@SpringBootApplication")) {
                return true;
            }
        }
    }
    false
}

/// `findGradleRoot`: the first ancestor (at most 10 up) with `settings.gradle[.kts]` or `gradlew`;
/// the start folder when there is none.
pub fn find_gradle_root(fs: &Fs, start: &str) -> String {
    let mut cur = start.to_string();
    for _ in 0..10 {
        if fs.has_any(&cur, &["settings.gradle", "settings.gradle.kts", "gradlew"]) {
            return cur;
        }
        match parent(&cur) {
            Some(p) if p != cur => cur = p,
            _ => return start.to_string(),
        }
    }
    start.to_string()
}

/// `findMavenRoot`: walks up while the parent's `pom.xml` lists the current directory as a `<module>`.
pub fn find_maven_root(fs: &Fs, start: &str) -> String {
    let mut cur = start.to_string();
    for _ in 0..10 {
        let Some(par) = parent(&cur).filter(|p| *p != cur) else { return cur };
        let Some(pom) = fs.read_in(&par, "pom.xml") else { return cur };
        let module = re(&format!(r"<module>\s*{}\s*</module>", regex::escape(base_name(&cur))));
        if !module.is_match(&pom) {
            return cur;
        }
        cur = par;
    }
    cur
}

/// `gradleModulePrefix`: `:api` for `/git/dds2/api` under the root `/git/dds2`, `""` for the root
/// itself or a path outside it. Either separator is accepted (the TS code knew only `/`).
pub fn gradle_module_prefix(root: &str, project: &str) -> String {
    let norm = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_string();
    let (root, project) = (norm(root), norm(project));
    if root == project {
        return String::new();
    }
    match project.strip_prefix(&format!("{root}/")) {
        Some(rel) => format!(":{}", rel.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(":")),
        None => String::new(),
    }
}

/// `detectGradleCommand`: the wrapper when the folder has a `gradlew`.
pub fn detect_gradle_command(fs: &Fs, folder: &str) -> &'static str {
    if fs.exists(&fs.child(folder, "gradlew")) { "./gradlew" } else { "gradle" }
}

static POM_DEVTOOLS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<artifactId>\s*spring-boot-devtools\s*</artifactId>"));

/// `hasSpringBootDevTools`: the build file declares `spring-boot-devtools`.
pub fn has_spring_boot_devtools(fs: &Fs, folder: &str) -> bool {
    for name in ["build.gradle", "build.gradle.kts"] {
        if fs.read_in(folder, name).is_some_and(|t| t.contains("spring-boot-devtools")) {
            return true;
        }
    }
    fs.read_in(folder, "pom.xml").is_some_and(|t| POM_DEVTOOLS.is_match(&t))
}

static LOGBACK_PATTERN: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<pattern\b[^>]*>.*?</pattern>"));
static LOG4J_PATTERN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<PatternLayout\b[^>]*\bpattern\s*="));

/// `hasCustomLogback`: a Logback / Log4j2 config of the module declares its own console pattern.
pub fn has_custom_logback(fs: &Fs, folder: &str) -> bool {
    ["logback-spring.xml", "logback.xml", "log4j2.xml", "log4j2-spring.xml"].iter().any(|name| {
        fs.read_in(folder, &format!("src/main/resources/{name}"))
            .is_some_and(|t| !t.is_empty() && (LOGBACK_PATTERN.is_match(&t) || LOG4J_PATTERN.is_match(&t)))
    })
}

fn profile_list(profiles: &str) -> Vec<&str> {
    profiles.split(',').map(str::trim).filter(|p| !p.is_empty()).collect()
}

static PROP_PORT: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*server\.port\s*[=:]\s*(\d+)\s*$"));
static YAML_SERVER: LazyLock<Regex> = LazyLock::new(|| re(r"^server:\s*$"));
static YAML_NESTED_PORT: LazyLock<Regex> = LazyLock::new(|| re(r"^\s+port:\s*(\d+)\s*$"));
static YAML_FLAT_PORT: LazyLock<Regex> = LazyLock::new(|| re(r"^server\.port:\s*(\d+)\s*$"));

/// `extractServerPort` of `readServerPort.ts`: `server.port` of a properties file, or the
/// `server:` / `  port:` (or flat `server.port:`) form of a YAML file. Placeholders are no port.
fn extract_server_port(text: &str, file: &str) -> Option<u32> {
    if file.ends_with(".properties") {
        return PROP_PORT.captures(&text.replace('\r', "")).and_then(|c| c[1].parse().ok());
    }
    let mut in_server = false;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if YAML_SERVER.is_match(line) {
            in_server = true;
            continue;
        }
        if in_server {
            if line.starts_with(|c: char| !c.is_whitespace()) {
                in_server = false;
                continue;
            }
            if let Some(c) = YAML_NESTED_PORT.captures(line) {
                return c[1].parse().ok();
            }
        }
        if let Some(c) = YAML_FLAT_PORT.captures(line) {
            return c[1].parse().ok();
        }
    }
    None
}

/// `detectSpringBootPort`: `server.port` of `src/main/resources/application[-<profile>].*` of the
/// folder itself; the last active profile wins, then the plain `application.*`.
pub fn detect_spring_boot_port(fs: &Fs, folder: &str, profiles: Option<&str>) -> Option<u32> {
    let scan = |suffix: &str| {
        ["properties", "yml", "yaml"].iter().find_map(|ext| {
            let name = format!("application{suffix}.{ext}");
            let text = fs.read_in(folder, &format!("src/main/resources/{name}"))?;
            extract_server_port(&text, &name).filter(|p| *p > 0)
        })
    };
    let list = profile_list(profiles.unwrap_or(""));
    list.iter().rev().find_map(|p| scan(&format!("-{p}"))).or_else(|| scan(""))
}

/// `readServerPort`: like [`detect_spring_boot_port`] over every `src/main/resources` of the
/// project (multi-module), at most 8 directories deep.
pub fn read_server_port(fs: &Fs, folder: &str, profiles: &str) -> Option<u32> {
    let dirs = resource_dirs(fs, folder);
    let from = |profile: Option<&str>| -> Option<u32> {
        let names: Vec<String> = match profile {
            Some(p) => ["properties", "yml", "yaml"].iter().map(|e| format!("application-{p}.{e}")).collect(),
            None => ["properties", "yml", "yaml"].iter().map(|e| format!("application.{e}")).collect(),
        };
        dirs.iter().find_map(|dir| names.iter().find_map(|n| extract_server_port(&fs.read_in(dir, n)?, n)))
    };
    profile_list(profiles).iter().rev().find_map(|p| from(Some(p))).or_else(|| from(None))
}

/// Every `<…>/src/main/resources` directory under `folder` (absolute), outside excluded dirs.
fn resource_dirs(fs: &Fs, folder: &str) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for rel in fs.find(folder, "**/src/main/resources/*", 10_000) {
        let segs: Vec<&str> = rel.split('/').collect();
        let Some(i) = segs.windows(3).position(|w| w == ["src", "main", "resources"]) else { continue };
        if segs[..i].iter().any(|s| EXCLUDE_DIRS.contains(s)) || i > 8 {
            continue;
        }
        let dir = segs[..i + 3].join("/");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.sort();
    dirs.into_iter().map(|d| fs.child(folder, &d)).collect()
}

/// `suggestClasspath` without the Java extension: the layout hint the user recomputes.
pub fn suggest_classpath(build_tool: BuildTool, p: Platform) -> String {
    let sep = p.path_list_sep();
    match build_tool {
        BuildTool::Maven => format!("target/classes{sep}target/dependency/*"),
        BuildTool::Gradle => format!("build/classes/java/main{sep}build/libs/*"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_and_names() {
        assert_eq!(parent("/a/b").as_deref(), Some("/a"));
        assert_eq!(parent("/a").as_deref(), Some("/"));
        assert_eq!(parent("/"), None);
        assert_eq!(parent("C:\\a\\b").as_deref(), Some("C:\\a"));
        assert_eq!(parent("C:\\a").as_deref(), Some("C:\\"));
        assert_eq!(parent("C:\\"), None);
        assert_eq!(base_name("/a/b/"), "b");
        assert_eq!(base_name("C:\\x\\api"), "api");
    }
}
