//! Running a build tool to discover what it offers (Gradle tasks, Maven plugin goals) for the
//! editor's "Load ..." buttons. The tool runs behind a `host::start` handle polled under a progress
//! task (`crate::proc`), so a cold Gradle daemon (well over 60 s) neither hits the task budget nor
//! blocks a call: each poll renews the budget, our own cap kills the process.

use openidea_plugin::host::{self, Task};
use openidea_plugin::{LogLevel, NotificationLevel, ProcessOutput, Project};
use serde_json::{json, Value};

use crate::editor::EditorSession;
use crate::launch::{render_script, LaunchSpec};
use crate::proc::{run_script_watched, WatchError};
use crate::util::platform::Platform;

/// Why a discovery run gave no output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoverError {
    /// The tool ran past our cap and was killed; `stderr` is what it wrote so far.
    TimedOut { command: String, cap_ms: u64, stderr: String },
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for DiscoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DiscoverError::TimedOut { command, cap_ms, stderr } => {
                write!(
                    f,
                    "{command} did not finish within {}s. A Gradle/Maven daemon that starts for the first time can take minutes — click the button again; the daemon is warm from this attempt and the retry usually finishes quickly.",
                    cap_ms / 1000
                )?;
                let tail = tail_of(stderr, 600);
                if !tail.trim().is_empty() {
                    write!(f, "\n\nLast output:\n{}", tail.trim())?;
                }
                Ok(())
            }
            DiscoverError::Cancelled => f.write_str("Cancelled."),
            DiscoverError::Failed(m) => f.write_str(m),
        }
    }
}

/// The last `max` bytes of `text`, on a character boundary.
pub fn tail_of(text: &str, max: usize) -> &str {
    let mut from = text.len().saturating_sub(max);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

/// The program as the user would type it (without the script's quoting) when it has no environment references.
pub fn shown_program(w: &crate::util::shell::Word, p: Platform) -> String {
    super::literal(w).unwrap_or_else(|| w.render(p))
}

/// Runs `spec` through the platform shell under `task`; a non-zero exit is not an error (see `status`).
pub fn run_tool(project: &Project, spec: &LaunchSpec, title: &str, p: Platform, task: &Task, cap_ms: u64) -> Result<ProcessOutput, DiscoverError> {
    let shown = shown_program(&spec.program, p);
    let script = render_script(spec, title, p);
    run_script_watched(project, &script, task, cap_ms).map_err(|e| match e {
        WatchError::TimedOut { stderr } => DiscoverError::TimedOut { command: shown, cap_ms, stderr },
        WatchError::Cancelled => DiscoverError::Cancelled,
        WatchError::Host(m) => DiscoverError::Failed(m),
    })
}

/// `schemaUpdate` of the editor page: the form is rebuilt from the session's context. The page
/// clears the busy state of an action button on it.
pub fn schema_update(session: &EditorSession) -> Value {
    json!({"cmd": "schemaUpdate", "kind": session.kind, "context": session.context, "pending": session.pending})
}

/// The replies to a "Load ..." action that failed (`EditorPanel.ts`: an error toast, an `error`
/// message and a `schemaUpdate` so the button's busy state ends). A cancelled load only ends it.
pub fn failure_replies(session: &EditorSession, label: &str, err: &DiscoverError) -> Vec<Value> {
    if *err == DiscoverError::Cancelled {
        return vec![schema_update(session)];
    }
    let text = err.to_string();
    host::log(LogLevel::Warn, &format!("Load {label} failed: {text}"));
    host::notify(NotificationLevel::Error, "Run Configurations", &format!("Loading {label} failed: {text}"));
    vec![json!({"cmd": "error", "message": format!("Load failed: {text}")}), schema_update(session)]
}
