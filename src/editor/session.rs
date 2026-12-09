//! The open dialog's state, kept in plugin storage (`editor-session`) between invocations.

use openidea_plugin::host::storage;
use openidea_plugin::{host, LogLevel, Project};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Storage key of the session. There is one dialog at a time.
pub const SESSION_KEY: &str = "editor-session";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Create,
    Edit,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Create => "create",
            Mode::Edit => "edit",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditorSession {
    pub mode: Mode,
    /// Configuration type (adapter kind).
    pub kind: String,
    /// Project folder, relative to the root with `/` (`""` is the root).
    pub folder: String,
    /// The configuration being edited (also set for a repaired invalid entry that has an id).
    pub config_id: Option<String>,
    /// Detection context the page builds the form schema from.
    pub context: Value,
    /// Field keys whose detection is still running.
    pub pending: Vec<String>,
    /// Root of the project the dialog edits.
    #[serde(default)]
    pub root: String,
    /// Create mode: folder (`group`) the new configuration goes into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Edit mode for an entry of run.json that failed validation: its index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid_index: Option<usize>,
}

impl EditorSession {
    pub fn new(mode: Mode, kind: &str, root: &str, folder: &str) -> EditorSession {
        EditorSession {
            mode,
            kind: kind.to_string(),
            folder: folder.to_string(),
            config_id: None,
            context: Value::Object(Map::new()),
            pending: Vec::new(),
            root: root.to_string(),
            group: None,
            invalid_index: None,
        }
    }

    pub fn load() -> Option<EditorSession> {
        let text = storage::get(SESSION_KEY).ok().flatten()?;
        match serde_json::from_str(&text) {
            Ok(s) => Some(s),
            Err(e) => {
                host::log(LogLevel::Warn, &format!("ignoring an unreadable editor session: {e}"));
                None
            }
        }
    }

    pub fn save(&self) {
        let text = serde_json::to_string(self).expect("a session always serializes");
        if let Err(e) = storage::set(SESSION_KEY, &text) {
            host::log(LogLevel::Warn, &format!("editor session not stored: {e}"));
        }
    }

    pub fn clear() {
        let _ = storage::delete(SESSION_KEY);
    }

    /// The open project the session belongs to.
    pub fn project(&self) -> Option<Project> {
        crate::launch::scripts::project_for(&self.root)
    }

    /// `Object.assign(context, patch)`.
    pub fn merge_context(&mut self, patch: &Value) {
        if !self.context.is_object() {
            self.context = Value::Object(Map::new());
        }
        if let (Value::Object(ctx), Value::Object(p)) = (&mut self.context, patch) {
            for (k, v) in p {
                ctx.insert(k.clone(), v.clone());
            }
        }
    }
}
