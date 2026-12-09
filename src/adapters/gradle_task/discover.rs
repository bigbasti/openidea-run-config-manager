//! `discoverGradleTasks.ts`: the tasks of a Gradle build from `gradle -q --console=plain tasks --all`.
//! The run itself lives in `mod.rs` (it needs the configuration); this is the output parser.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

/// One task of the listing (`GradleTaskEntry`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GradleTaskEntry {
    pub group: String,
    pub name: String,
    pub description: String,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

static GROUP: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z][A-Za-z0-9_ ]*$"));
static DASHES: LazyLock<Regex> = LazyLock::new(|| re(r"^-{3,}$"));
// `name - description`; names may be module-scoped (`:api:test`).
static WITH_DESCRIPTION: LazyLock<Regex> = LazyLock::new(|| re(r"^(:?[A-Za-z][A-Za-z0-9_:-]*)\s+-\s+(.*)$"));
static JUST_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^(:?[A-Za-z][A-Za-z0-9_:-]*)\s*$"));

/// `parseGradleTasksOutput`. Groups are "Title tasks" followed by a line of dashes; task lines are
/// `<name> - <description>` (or just `<name>`) at column 0; everything else is ignored.
pub fn parse_tasks_output(output: &str) -> Vec<GradleTaskEntry> {
    let lines: Vec<&str> = output.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut tasks = Vec::new();
    let mut group: Option<String> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let next = lines.get(i + 1).copied().unwrap_or("");
        i += 1;
        // Group header: a title followed by at least three dashes.
        if GROUP.is_match(line.trim()) && DASHES.is_match(next.trim()) {
            group = Some(line.trim().to_string());
            i += 1;
            continue;
        }
        // A blank line does not end the group (blank lines appear inside groups too).
        if line.trim().is_empty() {
            continue;
        }
        let Some(group) = &group else { continue };
        if let Some(m) = WITH_DESCRIPTION.captures(line) {
            tasks.push(GradleTaskEntry { group: group.clone(), name: m[1].to_string(), description: m[2].trim().to_string() });
        } else if let Some(m) = JUST_NAME.captures(line) {
            tasks.push(GradleTaskEntry { group: group.clone(), name: m[1].to_string(), description: String::new() });
        }
    }
    tasks
}
