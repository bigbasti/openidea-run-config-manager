//! The create/edit dialog (`[[contributes.dialogs]] id = "editor"`, page `web/editor.html`): the
//! VS Code extension's React form, fed by the adapters' detection (port of `src/ui/EditorPanel.ts`
//! and the add/edit commands of `src/extension.ts`).
//!
//! One dialog at a time. A second Add/Edit while it is open replaces the session and
//! re-initialises the open dialog, as the VS Code panel (a singleton) does.

pub mod bridge;
pub mod session;

use openidea_plugin::views::ViewEvent;
use openidea_plugin::{host, Invocation, LogLevel, PickItem, Project};
use serde_json::Value;

pub use session::{EditorSession, Mode, SESSION_KEY};

use crate::adapters;
use crate::util::platform::{self, Platform};

/// The dialog's view id.
pub const DIALOG: &str = "editor";

/// Timer of the slow (streaming) detection, scheduled after `init`.
pub const SLOW_TIMER: &str = "detect-slow";

/// Type-specific messages of the page (`recomputeClasspath`, `loadTasks`, `refreshContainers`,
/// `detectPort`, `validateProjectPath`, …), implemented by the adapters that need them.
/// `None`: not handled. The replies are posted in order; the session is saved afterwards.
pub trait EditorActions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>>;
}

/// `path` relative to `root` with `/` separators (`""` for the root itself), `None` outside it.
/// Windows paths compare case-insensitively and accept either separator.
pub fn relative_to_root(p: Platform, root: &str, path: &str) -> Option<String> {
    let norm = |s: &str| {
        let s = if p.is_windows() { s.replace('\\', "/") } else { s.to_string() };
        s.trim_end_matches('/').to_string()
    };
    let (root, path) = (norm(root), norm(path));
    let eq = |a: &str, b: &str| if p.is_windows() { a.eq_ignore_ascii_case(b) } else { a == b };
    if eq(&root, &path) {
        return Some(String::new());
    }
    let head = path.get(..root.len())?;
    let rest = path.get(root.len()..)?;
    if !eq(head, &root) || !rest.starts_with('/') {
        return None;
    }
    Some(rest.trim_start_matches('/').to_string())
}

/// Stores the session and shows the dialog; an open dialog is re-initialised with it.
fn open(project: &Project, mut s: EditorSession) -> Result<(), String> {
    let was_open = EditorSession::load().is_some();
    s.save();
    if was_open {
        bridge::send_init(project, &mut s);
    }
    host::reveal_view(DIALOG).map_err(|e| e.to_string())
}

/// Add Configuration: type, then (for types that need one) the project folder, then the dialog.
pub fn open_create(project: &Project, group: Option<&str>) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let mut all = adapters::all();
    all.sort_by_key(|a| a.label().to_lowercase());
    let items: Vec<PickItem> = all.iter().map(|a| PickItem::new(a.kind(), a.label())).collect();
    let Some(kind) = host::pick("Run configuration type", &items).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let adapter = adapters::adapter(&kind).ok_or_else(|| adapters::unsupported_message(&kind))?;
    let folder = if adapter.needs_folder_pick() {
        let Some(dir) = host::pick_directory("Project folder", Some(&root)).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        relative_to_root(platform::current(), &root, &dir)
            .ok_or_else(|| format!("The project folder must be inside the project ({root}); {dir} is not."))?
    } else {
        String::new()
    };
    let mut s = EditorSession::new(Mode::Create, &kind, &root, &folder);
    s.group = group.map(str::to_string);
    open(project, s)
}

/// Edit (`cfg:<id>`): the stored configuration.
pub fn open_edit(project: &Project, cfg: &crate::model::RunConfig) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    if adapters::adapter(cfg.kind()).is_none() {
        return Err(adapters::unsupported_message(cfg.kind()));
    }
    let mut s = EditorSession::new(Mode::Edit, cfg.kind(), &root, cfg.project_path());
    s.config_id = Some(cfg.id().to_string());
    open(project, s)
}

/// Fix (`bad:<i>`): an entry that failed validation opens with its raw object so it can be repaired.
pub fn open_fix(project: &Project, index: usize, raw: &Value) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let text = |k: &str| raw.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let kind = text("type").ok_or("This entry has no \"type\"; fix it in run.json.")?;
    if adapters::adapter(kind).is_none() {
        return Err(adapters::unsupported_message(kind));
    }
    let mut s = EditorSession::new(Mode::Edit, kind, &root, text("projectPath").unwrap_or(""));
    s.config_id = text("id").map(str::to_string);
    s.invalid_index = Some(index);
    open(project, s)
}

/// Events of the dialog: its page's messages and `closed`.
pub fn on_view_event(event: ViewEvent, ctx: &Invocation) {
    if event.closed() {
        EditorSession::clear();
        host::cancel_schedule(SLOW_TIMER);
        return;
    }
    let ViewEvent::Message(text) = event else { return };
    let Ok(msg) = serde_json::from_str::<Value>(&text) else {
        host::log(LogLevel::Warn, "ignoring a malformed editor message");
        return;
    };
    let project = EditorSession::load().and_then(|s| s.project()).or_else(|| ctx.project());
    match project {
        Some(p) => bridge::on_message(&p, &msg),
        None => host::log(LogLevel::Warn, "editor message without a project"),
    }
}

/// The `detect-slow` timer.
pub fn on_timer() {
    bridge::run_slow_detection();
}

#[cfg(test)]
mod tests;
