//! The dialog page's messages (port of `EditorPanel.handleMessage` in `src/ui/EditorPanel.ts`).
//! Rust never builds a form schema: it sends the adapter's `kind` and detection `context`,
//! and the page runs `schemaFor(kind, context)`.

use std::collections::HashSet;

use openidea_plugin::{host, FileDialog, LogLevel, NotificationLevel, Project};
use serde_json::{json, Map, Value};

use super::session::{EditorSession, Mode};
use super::{relative_to_root, DIALOG, SLOW_TIMER};
use crate::adapters::{self, Adapter, FieldError};
use crate::envfile::parse_dotenv;
use crate::launch::env_files;
use crate::model::{RunConfig, RunFile};
use crate::store::{ConfigStore, Loaded};
use crate::util::platform::{self, Platform};
use crate::vars::VarCtx;

/// Posts one message to the dialog page.
pub fn post(msg: Value) {
    if let Err(e) = host::post_view_message(DIALOG, &msg.to_string()) {
        host::log(LogLevel::Debug, &format!("editor message not posted: {e}"));
    }
}

fn post_error(message: &str) {
    post(json!({"cmd": "error", "message": message}));
}

/// A failure before `init`: the form shows nothing but "Loading…" until it has a schema, so the
/// user is told by a notification and the dialog is closed (`close` → `openidea.dialog.close()`).
fn fail_before_init(message: &str) {
    host::notify(NotificationLevel::Error, "Run Configurations", message);
    post(json!({"cmd": "close"}));
}

fn field_errors(errors: &[FieldError]) -> Value {
    let list: Vec<Value> = errors.iter().map(|e| json!({"fieldKey": e.field_key, "message": e.message})).collect();
    json!({"cmd": "fieldErrors", "errors": list})
}

fn current_file(project: &Project) -> Option<RunFile> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => Some(f),
        _ => None,
    }
}

pub(crate) fn root_name(root: &str) -> String {
    root.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// `deriveDefaultName` of `src/extension.ts`: the folder's basename, capitalised, then the type label.
pub fn derive_name(root: &str, folder: &str, label: &str) -> String {
    let base = folder.rsplit('/').find(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| root_name(root));
    let base = if base.is_empty() { "App".to_string() } else { base };
    let mut cs = base.chars();
    let pretty: String = cs.next().map(|c| c.to_uppercase().chain(cs).collect()).unwrap_or_default();
    format!("{pretty} {label}")
}

/// "Depends on" candidates: the other valid configurations of the file (`buildDependencyOptions`,
/// run configurations only — the IDE's launches and tasks are not offered).
fn dependency_options(project: &Project, exclude: Option<&str>) -> Value {
    let configs = current_file(project).map(|f| f.configs().0).unwrap_or_default();
    Value::Array(
        configs
            .iter()
            .filter(|c| Some(c.id()) != exclude)
            .map(|c| json!({"value": format!("rcm:{}", c.id()), "label": c.name(), "group": "Run configurations", "description": c.kind()}))
            .collect(),
    )
}

/// `{ ...a, ...b }` for objects, with `typeOptions` merged one level deeper.
pub(crate) fn overlay(base: &Value, top: &Value) -> Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    if let Some(top) = top.as_object() {
        for (k, v) in top {
            if k == "typeOptions" {
                let mut opts = out.get(k).and_then(Value::as_object).cloned().unwrap_or_default();
                if let Some(t) = v.as_object() {
                    opts.extend(t.clone());
                }
                out.insert(k.clone(), Value::Object(opts));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

/// The configuration the form opens with, plus errors to show right away (repaired entries).
fn initial_config(project: &Project, s: &mut EditorSession, adapter: &dyn Adapter, defaults: &Value) -> Result<(Value, Option<Value>), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    if let Some(index) = s.invalid_index {
        let file = current_file(project).ok_or("run.json cannot be read")?;
        let raw = file.raw_entry(index).ok_or("The entry to repair is no longer in run.json")?.clone();
        let mut cfg = overlay(defaults, &raw);
        if cfg.get("id").and_then(Value::as_str).is_none_or(str::is_empty) {
            cfg["id"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let shown = match RunConfig::from_value(cfg.clone()) {
            Ok(c) => {
                let errors = adapter.validate(&c);
                (!errors.is_empty()).then(|| field_errors(&errors))
            }
            Err(reason) => Some(json!({"cmd": "error", "message": format!("This entry is invalid: {reason}")})),
        };
        return Ok((cfg, shown));
    }
    if let (Mode::Edit, Some(id)) = (s.mode, s.config_id.as_deref()) {
        let cfg = current_file(project).and_then(|f| f.find(id)).ok_or_else(|| format!("Configuration not found: {id}"))?;
        return Ok((cfg.to_value(), None));
    }
    let base = json!({"env": {}, "programArgs": "", "vmArgs": ""});
    let mut top = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "name": derive_name(&root, &s.folder, adapter.label()),
        "type": s.kind,
        "projectPath": s.folder,
        "workspaceFolder": root_name(&root),
    });
    if let Some(g) = &s.group {
        top["group"] = json!(g);
    }
    let mut cfg = overlay(&overlay(&base, defaults), &top);
    if !cfg.get("typeOptions").is_some_and(Value::is_object) {
        cfg["typeOptions"] = json!({});
    }
    Ok((cfg, None))
}

/// `ready`: detection, then `init` (and the errors of a repaired entry), then the slow detection.
pub fn send_init(project: &Project, s: &mut EditorSession) {
    let Some(adapter) = adapters::adapter(&s.kind) else {
        fail_before_init(&adapters::unsupported_message(&s.kind));
        return;
    };
    let detection = {
        // Detection may probe installed tools.
        let _task = host::begin_task(&format!("Detecting {} settings", adapter.label()), false);
        adapter.detect(project, &s.folder)
    };
    s.context = if detection.context.is_object() { detection.context.clone() } else { json!({}) };
    s.pending = detection.pending.clone();
    let (config, shown) = match initial_config(project, s, adapter, &detection.defaults) {
        Ok(r) => r,
        Err(e) => {
            fail_before_init(&e);
            return;
        }
    };
    let exclude = config.get("id").and_then(Value::as_str).map(str::to_string);
    s.context["dependencyOptions"] = dependency_options(project, exclude.as_deref());
    s.save();
    post(json!({
        "cmd": "init",
        "mode": s.mode.as_str(),
        "config": config,
        "kind": s.kind,
        "context": s.context,
        "pending": s.pending,
        "workspaceFolderPath": project.root().unwrap_or_default(),
    }));
    if let Some(m) = shown {
        post(m);
    }
    if let Err(e) = host::schedule(SLOW_TIMER, 250) {
        host::log(LogLevel::Warn, &format!("slow detection not scheduled: {e}"));
    }
}

/// The `detect-slow` timer: streaming detection, one `schemaUpdate` (+ `configPatch`) per patch.
pub fn run_slow_detection() {
    let Some(mut s) = EditorSession::load() else { return };
    let (Some(project), Some(adapter)) = (s.project(), adapters::adapter(&s.kind)) else { return };
    let folder = s.folder.clone();
    {
        let _task = host::begin_task(&format!("Detecting {} settings", adapter.label()), false);
        adapter.detect_slow(&project, &folder, &mut |patch| {
            s.merge_context(&patch.context_patch);
            s.pending.retain(|k| !patch.resolved.contains(k));
            post(json!({"cmd": "schemaUpdate", "kind": s.kind, "context": s.context, "pending": s.pending}));
            if let Some(d) = patch.defaults_patch {
                post(json!({"cmd": "configPatch", "patch": d, "force": false}));
            }
        });
    }
    // The dialog may have been closed (or re-opened for another configuration) meanwhile.
    if EditorSession::load().is_some_and(|cur| cur.kind == s.kind && cur.root == s.root && cur.config_id == s.config_id) {
        s.save();
    }
}

/// `sanitizeConfig` of `EditorPanel.ts` (the parts common to every type).
pub fn sanitize(cfg: &Value) -> Value {
    let mut map = cfg.as_object().cloned().unwrap_or_default();
    let deps: Vec<Value> = map
        .get("dependsOn")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|d| {
                    let r = d.get("ref")?.as_str()?.trim();
                    if r.is_empty() {
                        return None;
                    }
                    let mut out = Map::new();
                    out.insert("ref".into(), json!(r));
                    if let Some(n) = d.get("delaySeconds").and_then(Value::as_f64).filter(|n| *n > 0.0) {
                        out.insert("delaySeconds".into(), json!(n.floor().clamp(0.0, 600.0) as u64));
                    }
                    Some(Value::Object(out))
                })
                .collect()
        })
        .unwrap_or_default();
    let group = map.get("group").and_then(Value::as_str).map(str::trim).filter(|g| !g.is_empty()).map(str::to_string);
    let env_files: Vec<Value> = map
        .get("envFiles")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|p| p.as_str().map(str::trim).filter(|p| !p.is_empty()).map(|p| json!(p))).collect())
        .unwrap_or_default();
    for (k, default) in [("env", json!({})), ("programArgs", json!("")), ("vmArgs", json!(""))] {
        if map.get(k).is_none_or(Value::is_null) {
            map.insert(k.into(), default);
        }
    }
    let mut set_or_drop = |k: &str, v: Option<Value>| match v {
        Some(v) => {
            map.insert(k.into(), v);
        }
        None => {
            map.shift_remove(k);
        }
    };
    set_or_drop("dependsOn", (!deps.is_empty()).then_some(Value::Array(deps)));
    set_or_drop("group", group.map(Value::String));
    set_or_drop("envFiles", (!env_files.is_empty()).then_some(Value::Array(env_files)));
    Value::Object(map)
}

/// Why an Edit-mode save of a deleted configuration saved nothing.
const GONE: &str = "This configuration no longer exists (it was deleted while the dialog was open). Nothing was saved.";

fn save(project: &Project, s: &EditorSession, msg: &Value) -> Result<(), String> {
    let mut cfg = sanitize(msg.get("config").unwrap_or(&Value::Null));
    match (s.mode, s.config_id.as_deref()) {
        // The session's id is authoritative: the page never chooses which entry is overwritten.
        (Mode::Edit, Some(id)) => cfg["id"] = json!(id),
        _ => {
            let taken = current_file(project).is_some_and(|f| cfg["id"].as_str().is_some_and(|id| f.find(id).is_some()));
            if taken || cfg["id"].as_str().is_none_or(str::is_empty) {
                cfg["id"] = json!(uuid::Uuid::new_v4().to_string());
            }
        }
    }
    let parsed = RunConfig::from_value(cfg.clone())?;
    let adapter = adapters::adapter(parsed.kind()).ok_or_else(|| adapters::unsupported_message(parsed.kind()))?;
    let errors = adapter.validate(&parsed);
    if !errors.is_empty() {
        post(field_errors(&errors));
        return Ok(());
    }
    post(field_errors(&[]));
    // Deleted while the dialog was open: create it again only when the user says so (M8).
    let mut recreate = false;
    if let (Mode::Edit, Some(id)) = (s.mode, s.config_id.as_deref()) {
        if current_file(project).is_some_and(|f| f.find(id).is_none()) {
            let body = format!("\"{}\" was deleted while it was open. Save it as a configuration again?", parsed.name());
            recreate = host::confirm("Save configuration", &body).map_err(|e| e.to_string())?;
            if !recreate {
                post_error(GONE);
                return Ok(());
            }
        }
    }
    let index = s.invalid_index;
    let edit_id = s.config_id.clone().filter(|_| s.mode == Mode::Edit);
    ConfigStore::mutate(project, |f| {
        if edit_id.as_deref().is_some_and(|id| f.find(id).is_none()) && !recreate {
            return Err(GONE.to_string());
        }
        // A repaired entry without an id is replaced where it stands.
        if let Some(i) = index.filter(|_| s.config_id.is_none()) {
            if f.raw_entry(i).is_some_and(|e| e.get("id").and_then(Value::as_str).is_none_or(str::is_empty)) {
                f.replace_at(i, parsed.to_value());
                return Ok(());
            }
        }
        f.upsert(cfg).map(|_| ())
    })?;
    post(json!({"cmd": "saved"}));
    crate::view::push_tree(project);
    Ok(())
}

/// Folder/file pickers start in the project; picks inside it come back root-relative.
fn picked_path(root: &str, picked: String) -> String {
    relative_to_root(platform::current(), root, &picked).unwrap_or(picked)
}

fn pick_folder(project: &Project) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let Some(dir) = host::pick_directory("Project folder", Some(&root)).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    match relative_to_root(platform::current(), &root, &dir) {
        Some(path) => post(json!({"cmd": "folderPicked", "path": path})),
        None => post_error(&format!("The project folder must be inside the project ({root}).")),
    }
    Ok(())
}

fn pick_env_file(project: &Project) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let dialog = FileDialog { save: false, name: None, filters: Vec::new() };
    if let Some(file) = host::pick_file("Add .env file", &dialog).map_err(|e| e.to_string())? {
        post(json!({"cmd": "envFilePicked", "path": picked_path(&root, file)}));
    }
    Ok(())
}

/// `loadEnvFiles` of `EnvFileLoader.ts`: relative paths resolve against the workspace root; a file
/// outside the project (or with `${…}` in its path) is read through the shell and cached for the
/// IDE's listing ([`env_files::read_fresh`]); `env` holds the shell environment once probed.
fn env_file_status(project: &Project, root: &str, path: &str, env: &mut Option<Vec<(String, String)>>) -> Value {
    let vars = VarCtx { workspace_folder: root.to_string(), cwd: root.to_string(), platform: platform::current() };
    match env_files::read_fresh(project, path, &vars, root, env) {
        Ok(text) => {
            let vars: Map<String, Value> = parse_dotenv(&text).into_iter().map(|(k, v)| (k, Value::String(v))).collect();
            json!({"path": path, "loaded": true, "count": vars.len(), "variables": vars})
        }
        Err(e) => json!({"path": path, "loaded": false, "count": 0, "variables": {}, "error": if e.missing { "missing" } else { "read-error" }, "errorDetail": e.detail}),
    }
}

fn load_env_files(project: &Project, msg: &Value) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let paths: Vec<&str> = msg.get("paths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|p| !p.trim().is_empty()).collect()).unwrap_or_default();
    let vars = VarCtx { workspace_folder: root.clone(), cwd: root.clone(), platform: platform::current() };
    // Shell reads (outside the project) get the budget of a task.
    let _task = paths
        .iter()
        .any(|p| !matches!(env_files::locate(p, &vars, &root), env_files::EnvLoc::Inside(_)))
        .then(|| host::begin_task("Reading env files", false));
    let mut env = None;
    let files: Vec<Value> = paths.iter().map(|p| env_file_status(project, &root, p, &mut env)).collect();
    post(json!({"cmd": "envFilesLoaded", "files": files}));
    Ok(())
}

/// Every `${…}` name in the string leaves of `v` (keys are never resolved).
fn var_refs(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            let mut rest = s.as_str();
            while let Some(start) = rest.find("${") {
                let after = &rest[start + 2..];
                let Some(end) = after.find('}') else { break };
                if end > 0 {
                    out.push(after[..end].trim().to_string());
                }
                rest = &after[end + 1..];
            }
        }
        Value::Array(a) => a.iter().for_each(|x| var_refs(x, out)),
        Value::Object(m) => m.values().for_each(|x| var_refs(x, out)),
        _ => {}
    }
}

/// The directory `${cwd}` names: `buildRoot` for the JVM build types, else the project path.
fn test_cwd(cfg: &Value, root: &str, p: Platform) -> String {
    let kind = cfg.get("type").and_then(Value::as_str).unwrap_or("");
    let opt = |k: &str| cfg.get("typeOptions").and_then(|o| o.get(k)).and_then(Value::as_str).unwrap_or("");
    let build_mode = matches!(opt("launchMode"), "maven" | "gradle");
    let uses_build_root = match kind {
        "spring-boot" | "java" => build_mode,
        "quarkus" | "maven-goal" | "gradle-task" => true,
        _ => false,
    };
    if uses_build_root && !opt("buildRoot").is_empty() {
        return opt("buildRoot").to_string();
    }
    p.join(root, cfg.get("projectPath").and_then(Value::as_str).unwrap_or(""))
}

fn test_variables(project: &Project, msg: &Value) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let p = platform::current();
    let cfg = msg.get("config").cloned().unwrap_or(Value::Null);
    // The environment probe and the env-file reads (outside the project through the shell).
    let _task = host::begin_task("Testing variables", false);
    let env = crate::probe::env(project);
    let mut known: HashSet<String> = env.iter().map(|(k, _)| k.clone()).collect();
    if let Some(e) = cfg.get("env").and_then(Value::as_object) {
        known.extend(e.keys().cloned());
    }
    let mut shell_env = Some(env.clone());
    for file in cfg.get("envFiles").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if let Some(vars) = env_file_status(project, &root, file, &mut shell_env).get("variables").and_then(Value::as_object) {
            known.extend(vars.keys().cloned());
        }
    }
    let mut refs = Vec::new();
    var_refs(&cfg, &mut refs);
    let builtin = |n: &str| matches!(n, "workspaceFolder" | "userHome" | "cwd" | "projectPath");
    let lookup = |n: &str| -> bool {
        let name = n.strip_prefix("env:").unwrap_or(n);
        if p.is_windows() { known.iter().any(|k| k.eq_ignore_ascii_case(name)) } else { known.contains(name) }
    };
    let mut unresolved: Vec<String> = refs.into_iter().filter(|n| !builtin(n) && !lookup(n)).collect::<HashSet<_>>().into_iter().collect();
    unresolved.sort();
    post(json!({
        "cmd": "variablesTested",
        "unresolved": unresolved,
        "builtins": {
            "workspaceFolder": root,
            "userHome": crate::probe::home_in(&env, p).unwrap_or_default(),
            "cwd": test_cwd(&cfg, &root, p),
        },
    }));
    Ok(())
}

/// Handles one message of the dialog page.
pub fn on_message(project: &Project, msg: &Value) {
    let cmd = msg.get("cmd").and_then(Value::as_str).unwrap_or("");
    if cmd == "pageError" {
        // The page could not build its form (see `toInbound` in `bridge/openidea.ts`); it closes itself.
        let message = msg.get("message").and_then(Value::as_str).unwrap_or("The configuration editor failed.");
        host::notify(NotificationLevel::Error, "Run Configurations", message);
        return;
    }
    let session = EditorSession::load();
    let Some(mut s) = session else {
        if cmd == "ready" {
            fail_before_init("Nothing to edit: open the dialog with Add Configuration or Edit.");
        }
        return;
    };
    let outcome = match cmd {
        "ready" => {
            send_init(project, &mut s);
            Ok(())
        }
        "cancel" => Ok(()),
        "save" => save(project, &s, msg),
        "pickFolder" => pick_folder(project),
        "pickEnvFile" => pick_env_file(project),
        "loadEnvFiles" => load_env_files(project, msg),
        "testVariables" => test_variables(project, msg),
        other => {
            let reply = adapters::adapter(&s.kind).and_then(|a| a.editor_actions()).and_then(|a| a.on_message(other, msg, &mut s));
            match reply {
                Some(replies) => {
                    s.save();
                    replies.into_iter().for_each(post);
                }
                None => host::log(LogLevel::Debug, &format!("editor: no handler for {other:?}")),
            }
            Ok(())
        }
    };
    if let Err(e) = outcome {
        post_error(&e);
    }
}
