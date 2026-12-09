//! `utils/validateBuildProjectPath.ts`: does a project path hold a Maven / Gradle project the
//! adapters can drive? When not, the nearest ancestor (inside the workspace) that does is suggested.

use serde_json::{json, Value};

use super::detect::{parent, Fs};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildPath {
    Ok,
    /// `suggestion` is relative to the workspace root (`""`: the root itself).
    Issue { reason: String, suggestion: Option<String> },
}

impl BuildPath {
    /// The `projectPathValidated` reply of the editor page.
    pub fn reply(&self, field_key: &str) -> Value {
        match self {
            BuildPath::Ok => json!({"cmd": "projectPathValidated", "fieldKey": field_key, "ok": true}),
            BuildPath::Issue { reason, suggestion } => {
                let mut v = json!({"cmd": "projectPathValidated", "fieldKey": field_key, "ok": false, "reason": reason});
                if let Some(s) = suggestion {
                    v["suggestion"] = json!(s);
                }
                v
            }
        }
    }
}

/// `path.resolve(root, rel)` for a `/` or `\` separated relative path: `.` and `..` collapse.
/// `None` when it climbs above the root.
fn resolve_inside(rel: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for seg in rel.trim().split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s => out.push(s.to_string()),
        }
    }
    Some(out)
}

fn has_build_file(fs: &Fs, dir: &str, build_tool: &str, accept_gradle_submodule: bool) -> bool {
    let has = |name: &str| fs.exists(&fs.child(dir, name));
    if matches!(build_tool, "maven" | "either") && has("pom.xml") {
        return true;
    }
    if matches!(build_tool, "gradle" | "either") {
        if has("gradlew") || has("settings.gradle") || has("settings.gradle.kts") {
            return true;
        }
        if accept_gradle_submodule && (has("build.gradle") || has("build.gradle.kts")) {
            return true;
        }
    }
    false
}

/// The nearest ancestor of `start` (at most the workspace root) with a build file.
fn ancestor_with_build_file(fs: &Fs, start: &str, build_tool: &str) -> Option<String> {
    let mut cur = parent(start)?;
    for _ in 0..20 {
        fs.rel(&cur)?;
        if has_build_file(fs, &cur, build_tool, false) {
            return Some(cur);
        }
        let next = parent(&cur)?;
        if next == cur {
            return None;
        }
        cur = next;
    }
    None
}

pub fn validate_build_project_path(fs: &Fs, project_path: &str, build_tool: &str) -> BuildPath {
    let Some(segs) = resolve_inside(project_path) else {
        let resolved = fs.platform.join(&fs.root, project_path.trim());
        return BuildPath::Issue {
            reason: format!("Path resolves outside the workspace folder ({resolved}). Did you paste an absolute path by mistake?"),
            suggestion: None,
        };
    };
    let resolved = fs.abs(&segs.join("/"));
    if has_build_file(fs, &resolved, build_tool, false) {
        return BuildPath::Ok;
    }
    // A Gradle module with its own build file whose root (wrapper / settings) is an ancestor.
    if matches!(build_tool, "gradle" | "either")
        && has_build_file(fs, &resolved, build_tool, true)
        && ancestor_with_build_file(fs, &resolved, "gradle").is_some()
    {
        return BuildPath::Ok;
    }
    let label = match build_tool {
        "maven" => "Maven (pom.xml)",
        "gradle" => "Gradle (build.gradle / gradlew)",
        _ => "Maven or Gradle",
    };
    match ancestor_with_build_file(fs, &resolved, build_tool) {
        Some(dir) => BuildPath::Issue { reason: format!("No {label} project found here."), suggestion: fs.rel(&dir) },
        None => BuildPath::Issue { reason: format!("No {label} project found at this path (or any parent within the workspace)."), suggestion: None },
    }
}
