//! `java-shared/findMainClasses.ts`: `main` / `@SpringBootApplication` classes under every
//! `src/main/{java,kotlin}` of the folder (build output skipped, at most 2000 files examined),
//! `@SpringBootApplication` classes first, then by name.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use super::detect::{Fs, EXCLUDE_DIRS};

const MAX_FILES: usize = 2000;
const MAX_DEPTH: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainClass {
    pub fqn: String,
    /// Absolute path of the source file.
    pub file: String,
    pub is_spring_boot: bool,
}

impl MainClass {
    /// `MainClassCandidate` of the TS code.
    pub fn to_json(&self) -> Value {
        json!({"fqn": self.fqn, "file": self.file, "isSpringBoot": self.is_spring_boot})
    }
}

static SPRING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@SpringBootApplication\b").expect("regex"));
static JAVA_MAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"public\s+static\s+void\s+main\s*\(").expect("regex"));
static KOTLIN_MAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bfun\s+main\s*\(").expect("regex"));
static PACKAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*package\s+([\w.]+)\s*;?").expect("regex"));

/// The source file (relative, `/`) when `rel` lies in a `src/main/(java|kotlin)` directory reached
/// without excluded directories, within the depth limits of the TS walk.
fn in_source_dir(rel: &str) -> bool {
    let segs: Vec<&str> = rel.split('/').collect();
    let Some(i) = segs.windows(3).position(|w| w[0] == "src" && w[1] == "main" && (w[2] == "java" || w[2] == "kotlin")) else {
        return false;
    };
    let inside = &segs[i + 3..];
    i <= MAX_DEPTH
        && inside.len() <= MAX_DEPTH + 1
        && !segs[..i].iter().any(|s| EXCLUDE_DIRS.contains(s))
        && !inside[..inside.len().saturating_sub(1)].iter().any(|s| EXCLUDE_DIRS.contains(s))
}

fn examine(text: &str, abs: &str, file_name: &str) -> Option<MainClass> {
    let is_spring_boot = SPRING.is_match(text);
    let has_main = JAVA_MAIN.is_match(text) || KOTLIN_MAIN.is_match(text);
    if !is_spring_boot && !has_main {
        return None;
    }
    let pkg = PACKAGE.captures(text).and_then(|c| c.get(1)).map_or("", |m| m.as_str());
    let class = file_name.strip_suffix(".java").or_else(|| file_name.strip_suffix(".kt")).unwrap_or(file_name);
    let fqn = if pkg.is_empty() { class.to_string() } else { format!("{pkg}.{class}") };
    Some(MainClass { fqn, file: abs.to_string(), is_spring_boot })
}

pub fn find_main_classes(fs: &Fs, folder: &str) -> Vec<MainClass> {
    let mut files: Vec<String> = Vec::new();
    for glob in ["**/src/main/java/**", "**/src/main/kotlin/**"] {
        files.extend(fs.find(folder, glob, 10_000).into_iter().filter(|r| in_source_dir(r)));
    }
    files.sort();
    files.dedup();
    let mut out: Vec<MainClass> = files
        .iter()
        .take(MAX_FILES)
        .filter(|r| r.ends_with(".java") || r.ends_with(".kt"))
        .filter_map(|rel| {
            let abs = fs.child(folder, rel);
            let text = fs.read(&abs)?;
            examine(&text, &abs, rel.rsplit('/').next().unwrap_or(rel))
        })
        .collect();
    out.sort_by(|a, b| {
        b.is_spring_boot
            .cmp(&a.is_spring_boot)
            .then_with(|| a.fqn.to_lowercase().cmp(&b.fqn.to_lowercase()))
            .then_with(|| a.fqn.cmp(&b.fqn))
    });
    out
}
