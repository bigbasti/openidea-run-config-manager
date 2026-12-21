//! What the tool window's buttons, context menu and keys do (port of the `runConfig.*` command
//! handlers of `src/extension.ts` and `src/services/GroupService.ts`). Every handled message ends
//! with a fresh tree.

use openidea_plugin::{host, Error, Invocation, LogLevel, NotificationLevel, PickItem, Position, Project, Range};
use serde_json::{json, Value};

use super::tree::{invalid_label, is_active, post_tree, push_tree, set_expanded};
use crate::model::run_file::is_valid_folder_path;
use crate::model::{RunConfig, RunFile};
use crate::runs::{self, unlisted, RunPhase, RunState};
use crate::store::{ConfigStore, Loaded};

/// Key of the "Create new folder…" entry of the Add-to-Group picker.
pub const NEW_GROUP_KEY: &str = "__new__";

const TITLE: &str = "Run Configurations";
const RUN_JSON: &str = ".vscode/run.json";

fn notify(level: NotificationLevel, body: &str) {
    host::notify(level, TITLE, body);
}

/// Reports an action's failure: an unsupported type is information, configurations the IDE has
/// not listed yet get one reload hint with a "Run in Terminal" button for all of them, anything
/// else is an error. Several failures (one per line) are split the same way; `"<name>: "` prefixes
/// of notices are dropped and duplicates shown once.
pub(crate) fn report(project: &Project, errors: &str) {
    let strip = |l: &'_ str| -> String { l.rsplit_once(": ").filter(|(_, m)| crate::adapters::is_unsupported(m)).map_or(l, |(_, m)| m).to_string() };
    let mut info: Vec<String> = Vec::new();
    let mut not_listed: Vec<(String, String)> = Vec::new();
    let mut other: Vec<&str> = Vec::new();
    for line in errors.lines().filter(|l| !l.is_empty()) {
        if let Some(c) = unlisted::parse(line) {
            if !not_listed.contains(&c) {
                not_listed.push(c);
            }
        } else if crate::adapters::is_unsupported(line) {
            let m = strip(line);
            if !info.contains(&m) {
                info.push(m);
            }
        } else {
            other.push(line);
        }
    }
    if !info.is_empty() {
        notify(NotificationLevel::Info, &info.join("\n"));
    }
    unlisted::notify(project, &not_listed);
    if !other.is_empty() {
        notify(NotificationLevel::Error, &other.join("\n"));
    }
}

#[cfg(test)]
pub(crate) fn report_for_test(project: &Project, errors: &str) {
    report(project, errors);
}

fn prompt_err(e: Error) -> String {
    e.to_string()
}

/// The row a page key names.
enum Target {
    Config(String),
    /// One of OpenIDEA's own saved configurations (`oi:<id>`).
    Native(String),
    /// The "OpenIDEA Run Configs" group.
    NativeGroup,
    Invalid(usize),
    Group(String),
    Unknown,
}

/// The current file: the last good one while run.json has a syntax error.
fn current_file(project: &Project) -> Option<RunFile> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => Some(f),
        _ => None,
    }
}

/// `dep:<root id>:<i>.<j>…` follows the `dependsOn` indexes from the root configuration.
fn resolve_dep(file: &RunFile, rest: &str) -> Option<String> {
    let (root, path) = rest.rsplit_once(':')?;
    let (configs, _) = file.configs();
    let mut id = root.to_string();
    for step in path.split('.') {
        let i: usize = step.parse().ok()?;
        let cfg = configs.iter().find(|c| c.id() == id)?;
        id = cfg.depends_on().get(i)?.reference.strip_prefix("rcm:")?.to_string();
    }
    Some(id)
}

fn target(project: &Project, key: &str) -> Target {
    if let Some(id) = key.strip_prefix(super::tree::NATIVE_PREFIX) {
        return Target::Native(id.to_string());
    }
    if key == super::tree::NATIVE_GROUP_KEY {
        return Target::NativeGroup;
    }
    if let Some(id) = key.strip_prefix("cfg:") {
        return Target::Config(id.to_string());
    }
    if let Some(i) = key.strip_prefix("bad:").and_then(|i| i.parse().ok()) {
        return Target::Invalid(i);
    }
    if let Some(path) = key.strip_prefix("grp:") {
        return Target::Group(path.to_string());
    }
    if let Some(rest) = key.strip_prefix("dep:") {
        if let Some(id) = current_file(project).and_then(|f| resolve_dep(&f, rest)) {
            return Target::Config(id);
        }
    }
    Target::Unknown
}

fn find_config(project: &Project, id: &str) -> Result<RunConfig, String> {
    current_file(project).and_then(|f| f.find(id)).ok_or_else(|| format!("Configuration not found: {id}"))
}

fn mutate(project: &Project, f: impl FnOnce(&mut RunFile) -> Result<(), String>) -> Result<(), String> {
    ConfigStore::mutate(project, f).map(|_| ())
}

/// Handles one message of the tree page.
pub fn on_tree_message(msg: &Value, ctx: &Invocation) -> Result<(), Error> {
    let project = ctx.project().ok_or_else(|| Error::Invalid("the Run Configurations window needs a project".into()))?;
    let text = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("");
    let outcome = match text("cmd") {
        "ready" => {
            post_tree(&project, true);
            // Detached runs are checked for re-attach by a timer (the page never waits for a probe).
            crate::runs::reattach::schedule_check(&project.root()?);
            return Ok(());
        }
        "action" => action(&project, text("action"), text("key")),
        "drop" => drop(&project, text("source"), msg.get("target").and_then(Value::as_str)),
        "toolbar" => toolbar(&project, text("id")),
        "toggle" => {
            let root = project.root()?;
            set_expanded(&root, text("key"), msg.get("expanded").and_then(Value::as_bool).unwrap_or(true));
            return Ok(());
        }
        other => {
            host::log(LogLevel::Warn, &format!("unknown tree message {other:?}"));
            return Ok(());
        }
    };
    if let Err(e) = outcome {
        report(&project, &e);
    }
    push_tree(&project);
    Ok(())
}

/// Find Action commands of the manifest that mirror the toolbar, and the hidden `run-in-terminal`
/// (the reload hint's button; its argument is config ids, one per line).
pub fn run_command(command: &str, ctx: &Invocation, input: Option<&str>) -> Result<Option<String>, Error> {
    if command == "show" {
        host::reveal_view(super::VIEW)?;
        return Ok(None);
    }
    if command == "permissions" {
        host::open_permissions()?;
        return Ok(None);
    }
    let project = ctx.project().ok_or_else(|| Error::Invalid("open a project first".into()))?;
    match command {
        "add" | "refresh" | "open-run-json" | "stop-all" | "auto-create" | "find-blocking-ports" => {
            if let Err(e) = toolbar(&project, command) {
                report(&project, &e);
            }
            push_tree(&project);
            Ok(None)
        }
        unlisted::RUN_IN_TERMINAL => {
            let errors: Vec<String> = input
                .unwrap_or("")
                .lines()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .filter_map(|id| runs::run_in_terminal(&project, id).err().map(|e| format!("{}: {e}", find_config(&project, id).map_or(id.to_string(), |c| c.name().to_string()))))
                .collect();
            if !errors.is_empty() {
                report(&project, &errors.join("\n"));
            }
            push_tree(&project);
            Ok(None)
        }
        crate::runs::config_cache::FIX_COMMAND => {
            if let Some(id) = input.map(str::trim).filter(|id| !id.is_empty()) {
                crate::runs::config_cache::apply(&project, id);
            }
            Ok(None)
        }
        other => Err(Error::NotFound(format!("command {other}"))),
    }
}

// ---- inline / context-menu actions ----

fn action(project: &Project, action: &str, key: &str) -> Result<(), String> {
    let t = target(project, key);
    if let Some(build) = action.strip_prefix("build:") {
        return match t {
            Target::Config(id) => crate::build_actions::run_action(&id, build, project),
            _ => Ok(()),
        };
    }
    match (action, t) {
        ("run" | "debug" | "stop" | "restart" | "edit", Target::Native(id)) => crate::native::act(project, action, &id),
        ("edit-native", Target::NativeGroup) => host::open_edit_configurations(None).map_err(|e| e.to_string()),
        ("run", Target::Config(id)) if asks_placeholders(project, &id) => {
            crate::adapters::http_request::dialog::open(project, &find_config(project, &id)?)
        }
        ("run", Target::Config(id)) if !ports_free(project, &id)? => Ok(()),
        ("run", Target::Config(id)) => runs::start_with_deps(project, &id).map(|_| ()),
        ("debug", Target::Config(id)) if !ports_free(project, &id)? => Ok(()),
        ("debug", Target::Config(id)) => runs::start_with_deps_as(project, &id, true).map(|_| ()),
        ("run-monitored" | "debug-monitored", Target::Config(id)) if !ports_free(project, &id)? => Ok(()),
        ("run-monitored", Target::Config(id)) => runs::start_with_deps_monitored(project, &id, false).map(|_| ()),
        ("debug-monitored", Target::Config(id)) => runs::start_with_deps_monitored(project, &id, true).map(|_| ()),
        ("open-monitor", Target::Config(id)) => crate::monitor::view::open(&project.root().map_err(|e| e.to_string())?, &id),
        ("run-net-monitored" | "debug-net-monitored", Target::Config(id)) if !ports_free(project, &id)? => Ok(()),
        ("run-net-monitored", Target::Config(id)) => runs::start_with_deps_network(project, &id, false).map(|_| ()),
        ("debug-net-monitored", Target::Config(id)) => runs::start_with_deps_network(project, &id, true).map(|_| ()),
        ("open-net-monitor", Target::Config(id)) => crate::netmon::view::open(&project.root().map_err(|e| e.to_string())?, &id),
        ("run-in-terminal", Target::Config(id)) => runs::run_in_terminal(project, &id).map(|_| ()),
        ("stop", Target::Config(id)) => runs::stop(project, &id),
        ("restart", Target::Config(id)) => runs::restart(project, &id),
        ("forget", Target::Config(id)) => runs::forget(project, &id),
        ("edit" | "fix", Target::Config(id)) => crate::editor::open_edit(project, &find_config(project, &id)?),
        ("edit" | "fix", Target::Invalid(i)) => {
            let file = current_file(project).ok_or("run.json cannot be read")?;
            let raw = file.raw_entry(i).ok_or("entry not found")?.clone();
            crate::editor::open_fix(project, i, &raw)
        }
        ("clone", Target::Config(id)) => clone(project, &id),
        ("delete", Target::Config(id)) => delete(project, &id),
        ("delete", Target::Invalid(i)) => delete_invalid(project, i),
        ("open", Target::Config(_)) => open_run_json(project, None),
        ("open", Target::Invalid(i)) => open_run_json(project, Some(i)),
        ("add-to-group", Target::Config(id)) => add_to_group(project, &id),
        ("remove-from-group", Target::Config(id)) => mutate(project, |f| {
            f.set_group(&id, None);
            Ok(())
        }),
        ("add-item", Target::Group(path)) => add_item(project, &path),
        ("run-group-sequential", Target::Group(path)) => runs::run_group(project, &path, true),
        ("run-group-parallel", Target::Group(path)) => runs::run_group(project, &path, false),
        ("debug-group-sequential", Target::Group(path)) => runs::run_group_as(project, &path, true, true),
        ("debug-group-parallel", Target::Group(path)) => runs::run_group_as(project, &path, false, true),
        ("stop-group", Target::Group(path)) => runs::stop_group(project, &path),
        ("rename-group", Target::Group(path)) => rename_group(project, &path),
        ("delete-group", Target::Group(path)) => delete_group(project, &path),
        (a, _) => {
            host::log(LogLevel::Warn, &format!("ignoring tree action {a:?} on {key:?}"));
            Ok(())
        }
    }
}

/// An HTTP request with `{NAME:DEFAULT}` placeholders: a tree Run asks for the values first.
fn asks_placeholders(project: &Project, id: &str) -> bool {
    find_config(project, id).is_ok_and(|c| crate::adapters::http_request::dialog::asks(&c))
}

/// The port-conflict check of a single Run / Debug from the tree (`ports::guard`): `false` when the
/// user cancelled. Group runs and dependency chains are not checked (one question per member
/// would be too many), nor are restarts (the plugin's own run frees its port as it stops).
fn ports_free(project: &Project, id: &str) -> Result<bool, String> {
    crate::ports::guard::check(project, &find_config(project, id)?)
}

/// Drag and drop in the tree (`handleDrop` of the VS Code tree provider). A configuration dropped
/// on a folder moves into it (last); on another configuration, right before it and into its folder;
/// anywhere else (a type bucket, a dependency row, empty space) to the top level (last). A folder
/// dropped on a folder is nested into it; anywhere else it goes to the top level.
fn drop(project: &Project, source: &str, target: Option<&str>) -> Result<(), String> {
    let target = target.map(|k| target_row(project, k)).unwrap_or(Target::Unknown);
    match target_row(project, source) {
        Target::Config(id) => {
            let (before, group) = match &target {
                Target::Config(t) if *t == id => return Ok(()),
                Target::Config(t) => (Some(t.clone()), find_config(project, t)?.group().map(str::to_string)),
                Target::Group(path) => (None, Some(path.clone())),
                _ => (None, None),
            };
            mutate(project, |f| {
                f.move_config(&id, before.as_deref(), group.as_deref());
                Ok(())
            })
        }
        Target::Group(path) => {
            let parent = match &target {
                Target::Group(p) => p.clone(),
                _ => String::new(),
            };
            mutate(project, |f| f.move_group(&path, &parent)).map_err(|e| format!("Move folder failed: {e}"))
        }
        _ => Ok(()),
    }
}

/// [`target`] for a drop: a dependency row stays a dependency row (it is not its configuration).
fn target_row(project: &Project, key: &str) -> Target {
    if key.starts_with("dep:") { Target::Unknown } else { target(project, key) }
}

fn clone(project: &Project, id: &str) -> Result<(), String> {
    let cfg = find_config(project, id)?;
    let suggested = format!("{} (copy)", cfg.name());
    let Some(name) = host::input(&format!("Clone \"{}\" — name", cfg.name()), Some(&suggested)).map_err(prompt_err)? else {
        return Ok(());
    };
    let name = name.trim();
    if name.is_empty() {
        return Err("Name is required".into());
    }
    let mut copy = cfg.to_value();
    copy["id"] = json!(uuid::Uuid::new_v4().to_string());
    copy["name"] = json!(name);
    mutate(project, |f| {
        f.insert_new(copy);
        Ok(())
    })
}

fn delete(project: &Project, id: &str) -> Result<(), String> {
    let cfg = find_config(project, id)?;
    if !host::confirm("Delete", &format!("Delete run configuration \"{}\"?", cfg.name())).map_err(prompt_err)? {
        return Ok(());
    }
    mutate(project, |f| {
        f.remove(id);
        Ok(())
    })
}

fn delete_invalid(project: &Project, index: usize) -> Result<(), String> {
    let file = current_file(project).ok_or("run.json cannot be read")?;
    let label = invalid_label(file.raw_entry(index).ok_or("entry not found")?, index);
    if !host::confirm("Delete", &format!("Delete run configuration \"{label}\"?")).map_err(prompt_err)? {
        return Ok(());
    }
    mutate(project, |f| {
        f.remove_at(index);
        Ok(())
    })
}

/// Line of the `index`-th entry of `configurations` in the `JSON.stringify(…, null, 2)` layout.
fn entry_line(text: &str, index: usize) -> Option<u32> {
    let start = text.lines().position(|l| l.trim_start().starts_with("\"configurations\""))?;
    let line = text.lines().enumerate().skip(start + 1).filter(|(_, l)| *l == "    {").nth(index)?.0;
    u32::try_from(line).ok()
}

#[cfg(test)]
pub(crate) fn entry_line_for_test(text: &str, index: usize) -> Option<u32> {
    entry_line(text, index)
}

/// Opens run.json (an empty skeleton is created first when missing), at entry `index` when given.
fn open_run_json(project: &Project, index: Option<usize>) -> Result<(), String> {
    if matches!(ConfigStore::load(project), Loaded::Missing) {
        mutate(project, |_| Ok(()))?;
    }
    let selection = index.and_then(|i| entry_line(&project.read_file(RUN_JSON).ok()?, i)).map(|line| {
        let at = Position { line, character: 0 };
        Range::new(at, at)
    });
    host::open_editor(RUN_JSON, selection).map_err(|e| e.to_string())
}

fn add_to_group(project: &Project, id: &str) -> Result<(), String> {
    let file = current_file(project).ok_or("run.json cannot be read")?;
    let cfg = file.find(id).ok_or_else(|| format!("Configuration not found: {id}"))?;
    let existing = file.groups();
    let mut items: Vec<PickItem> = existing
        .iter()
        .map(|p| PickItem::new(p, p).description(if p.contains('/') { "sub-folder" } else { "folder" }))
        .collect();
    items.push(PickItem::new(NEW_GROUP_KEY, "Create new folder…").description("type a name (slashes allowed for nested folders)"));
    let Some(pick) = host::pick(&format!("Add \"{}\" to which folder?", cfg.name()), &items).map_err(prompt_err)? else {
        return Ok(());
    };
    let target = if pick == NEW_GROUP_KEY {
        let Some(path) = host::input("New folder path (e.g. Backend, Smoke test, or Backend/API)", None).map_err(prompt_err)? else {
            return Ok(());
        };
        path.trim().to_string()
    } else {
        pick
    };
    if !is_valid_folder_path(&target) {
        return Err("Folder paths use \"/\" as separator; segments cannot be empty.".into());
    }
    mutate(project, |f| {
        f.set_group(id, Some(&target));
        Ok(())
    })
}

fn add_item(project: &Project, path: &str) -> Result<(), String> {
    let items = [
        PickItem::new("subfolder", "Add sub-folder").description("Create an empty sub-folder under this one"),
        PickItem::new("existing", "Add an existing configuration").description("Move a config from another folder (or top-level) into this folder"),
        PickItem::new("new", "New configuration…").description("Create a configuration in this folder"),
    ];
    match host::pick(&format!("Add to \"{path}\""), &items).map_err(prompt_err)?.as_deref() {
        Some("subfolder") => {
            let Some(name) = host::input(&format!("New sub-folder under \"{path}\""), None).map_err(prompt_err)? else {
                return Ok(());
            };
            let name = name.trim();
            if name.is_empty() || name.contains('/') {
                return Err("A folder name cannot be empty or contain \"/\" (sub-folders are added one level at a time).".into());
            }
            let full = format!("{path}/{name}");
            if current_file(project).is_some_and(|f| f.groups().contains(&full)) {
                return Err(format!("Folder \"{full}\" already exists"));
            }
            mutate(project, |f| {
                f.add_group(&full);
                Ok(())
            })
        }
        Some("existing") => {
            let file = current_file(project).ok_or("run.json cannot be read")?;
            let candidates: Vec<PickItem> = file
                .configs()
                .0
                .iter()
                .filter(|c| c.group().unwrap_or("") != path)
                .map(|c| {
                    let at = c.group().map_or("currently top-level".to_string(), |g| format!("currently in: {g}"));
                    PickItem::new(c.id(), c.name()).description(&at)
                })
                .collect();
            if candidates.is_empty() {
                notify(NotificationLevel::Info, &format!("No other configurations available to add to \"{path}\"."));
                return Ok(());
            }
            let Some(id) = host::pick(&format!("Add a configuration to \"{path}\""), &candidates).map_err(prompt_err)? else {
                return Ok(());
            };
            mutate(project, |f| {
                f.set_group(&id, Some(path));
                Ok(())
            })
        }
        Some("new") => crate::editor::open_create(project, Some(path)),
        _ => Ok(()),
    }
}

/// Configurations of a folder and its sub-folders (`GroupService.members(…, recursive)`).
fn members(project: &Project, path: &str) -> Vec<RunConfig> {
    let Some(file) = current_file(project) else { return Vec::new() };
    file.configs()
        .0
        .into_iter()
        .filter(|c| c.group().map(str::trim).is_some_and(|g| g == path || g.starts_with(&format!("{path}/"))))
        .collect()
}

fn active_ids(project: &Project) -> Vec<String> {
    let Ok(root) = project.root() else { return Vec::new() };
    // Detached runs too: Stop is tried through the host first.
    RunState::load(&root).records.iter().filter(|r| is_active(r) || r.is_detached()).map(|r| r.config_id.clone()).collect()
}

fn rename_group(project: &Project, path: &str) -> Result<(), String> {
    let (parent, current) = match path.rsplit_once('/') {
        Some((p, n)) => (Some(p), n),
        None => (None, path),
    };
    let Some(next) = host::input(&format!("Rename folder \"{path}\""), Some(current)).map_err(prompt_err)? else {
        return Ok(());
    };
    let next = next.trim();
    if next.is_empty() {
        return Err("Folder name cannot be empty".into());
    }
    if next.contains('/') {
        return Err("\"/\" isn't allowed in a folder name".into());
    }
    if next == current {
        return Ok(());
    }
    let full = parent.map_or(next.to_string(), |p| format!("{p}/{next}"));
    if current_file(project).is_some_and(|f| f.groups().contains(&full)) {
        return Err(format!("Folder \"{full}\" already exists"));
    }
    mutate(project, |f| {
        f.rename_group(path, &full);
        Ok(())
    })
}

fn delete_group(project: &Project, path: &str) -> Result<(), String> {
    let count = members(project, path).len();
    let detail = if count > 0 {
        format!(
            "Delete folder \"{path}\"?\n\nThe {count} member config(s) (including in sub-folders) will NOT be deleted — they'll move back to the top level. Sub-folders themselves will be removed."
        )
    } else {
        format!("Delete folder \"{path}\"?\n\nThe folder is empty.")
    };
    if !host::confirm("Delete Folder", &detail).map_err(prompt_err)? {
        return Ok(());
    }
    mutate(project, |f| {
        f.delete_group(path);
        Ok(())
    })
}

// ---- title toolbar ----

fn toolbar(project: &Project, id: &str) -> Result<(), String> {
    match id {
        "add" => crate::editor::open_create(project, None),
        "auto-create" => auto_create(project),
        "stop-all" => stop_all(project),
        "find-blocking-ports" => crate::ports::dialog::open(project),
        "refresh" => Ok(()),
        "toggle-native" => {
            super::tree::toggle_native(&project.root().map_err(|e| e.to_string())?);
            Ok(())
        }
        "open-run-json" => open_run_json(project, None),
        "permissions" => host::open_permissions().map_err(|e| e.to_string()),
        other => {
            host::log(LogLevel::Warn, &format!("unknown toolbar button {other:?}"));
            Ok(())
        }
    }
}

/// Auto-create: pick a folder, scan it (in a task), pick from what was found, insert the picks.
fn auto_create(project: &Project) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let Some(dir) = host::pick_directory("Scan this directory for modules", Some(&root)).map_err(prompt_err)? else {
        return Ok(());
    };
    let base = crate::editor::relative_to_root(crate::util::platform::current(), &root, &dir)
        .ok_or_else(|| format!("The folder to scan must be inside the project ({root}); {dir} is not."))?;
    let scan = {
        let task = host::begin_task("Auto-creating run configurations", true);
        crate::scanner::scan(project, &base, crate::scanner::BUDGET, &task)
    };
    if let Some(why) = &scan.stopped {
        notify(NotificationLevel::Warning, why);
    }
    if scan.found.is_empty() {
        let mut body = "Auto-create found no recognised modules under the chosen folder.".to_string();
        if !scan.skipped.is_empty() {
            body = format!("Nothing new: {} already have a configuration ({}).", scan.skipped.len(), scan.skipped.join(", "));
        }
        notify(NotificationLevel::Info, &body);
        return Ok(());
    }
    let items: Vec<PickItem> = scan
        .found
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let path = c["projectPath"].as_str().filter(|p| !p.is_empty()).unwrap_or("(project root)");
            // `PickItem` has no preselection, so incomplete ones are only marked in the label.
            let name = c["name"].as_str().unwrap_or("");
            let label = match scan.incomplete.get(i).and_then(Option::as_ref) {
                Some(why) => format!("{name} (incomplete: {why})"),
                None => name.to_string(),
            };
            PickItem::new(&i.to_string(), &label).description(&format!("{} · {path}", crate::model::type_label(c["type"].as_str().unwrap_or(""))))
        })
        .collect();
    let Some(keys) = host::pick_many("Create run configurations", &items).map_err(prompt_err)? else {
        return Ok(());
    };
    let picked: Vec<usize> = keys.iter().filter_map(|k| k.parse().ok()).collect();
    if picked.is_empty() {
        return Ok(());
    }
    let names = crate::scanner::insert_picked(project, &scan.found, &picked)?;
    let n = names.len();
    let mut body = format!("Created {n} configuration{}:\n{}", if n == 1 { "" } else { "s" }, names.iter().map(|m| format!("  • {m}")).collect::<Vec<_>>().join("\n"));
    if !scan.skipped.is_empty() {
        body.push_str(&format!("\nSkipped {} already existing.", scan.skipped.len()));
    }
    notify(NotificationLevel::Info, &body);
    Ok(())
}

fn stop_all(project: &Project) -> Result<(), String> {
    let known: Vec<String> = current_file(project).map(|f| f.configs().0.iter().map(|c| c.id().to_string()).collect()).unwrap_or_default();
    let running: Vec<String> = active_ids(project).into_iter().filter(|id| known.contains(id)).collect();
    let root = project.root().map_err(|e| e.to_string())?;
    let queued = RunState::load(&root).records.iter().any(|r| r.phase == RunPhase::Queued);
    if running.is_empty() && !queued {
        return Ok(());
    }
    let n = running.len();
    let body = match (n, queued) {
        (0, _) => "Cancel the dependency chains that are still starting?".to_string(),
        (n, false) => format!("Stop {n} running configuration{}?", if n == 1 { "" } else { "s" }),
        (n, true) => format!("Stop {n} running configuration{} and cancel the dependency chains that are still starting?", if n == 1 { "" } else { "s" }),
    };
    if !host::confirm("Stop All", &body).map_err(prompt_err)? {
        return Ok(());
    }
    // Chains first: a dependency stopped below must not make a chain start its next step, or
    // report it as failed.
    runs::orchestrator::cancel_all(&root);
    let mut st = RunState::load(&root);
    st.records.retain(|r| !r.is_pending());
    st.save();
    let configs = current_file(project).map(|f| f.configs().0).unwrap_or_default();
    let targets: Vec<(String, String)> = running
        .into_iter()
        .map(|id| {
            let name = configs.iter().find(|c| c.id() == id).map_or(id.clone(), |c| c.name().to_string());
            (id, name)
        })
        .collect();
    stop_each(&targets, |id| runs::stop(project, id))
}

/// Stops every `(id, name)`; the failures, one line each, become the action's error.
pub(crate) fn stop_each(targets: &[(String, String)], stop: impl Fn(&str) -> Result<(), String>) -> Result<(), String> {
    let errors: Vec<String> = targets.iter().filter_map(|(id, name)| stop(id).err().map(|e| format!("Stop {name}: {e}"))).collect();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

