//! Project-file detection shared by the Java adapters (`findBuildRoot.ts`, `suggestClasspath.ts`,
//! the `Fs` file access of the detection code).
//!
//! Paths are absolute (the TS code works on `fsPath`s). Inside the project they are read through
//! `Project`; ancestors above the project root (a Maven reactor or Gradle root the project is a
//! module of) through `probe`, i.e. the platform shell.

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

const MAX_DEPTH: usize = 10;

/// The `resources` directories under `folder` (relative, `/`) with the files directly inside them.
pub fn resources_dirs(fs: &Fs, folder: &str) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
    let mut dirs: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = std::collections::BTreeMap::new();
    for rel in fs.find(folder, "**/resources/*", 20_000) {
        let segs: Vec<&str> = rel.split('/').collect();
        // The walk stops at the first `resources` directory and scans only its direct children.
        let Some(i) = segs.iter().position(|s| *s == "resources") else { continue };
        if i + 2 != segs.len() || i > MAX_DEPTH || segs[..i].iter().any(|s| EXCLUDE_DIRS.contains(s)) {
            continue;
        }
        dirs.entry(segs[..=i].join("/")).or_default().insert(segs[i + 1].to_string());
    }
    dirs
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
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

/// `gradleModulePrefix`: `:api` for `/git/shop/api` under the root `/git/shop`, `""` for the root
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
