//! Python: a script, a module (`-m`), a framework (Django, Flask, FastAPI/Starlette through
//! uvicorn, gunicorn, Celery, typer/click), pytest or a custom interpreter command.
//! Port of `src/adapters/python/PythonAdapter.ts` (detect, detectStreaming, buildCommand) with
//! `buildPythonCommand.ts`, `detectFrameworks.ts`, `findEntryPoints.ts`, `findAsgiApps.ts`,
//! `detectPythonPort.ts` and `frameworkCommands.ts`, plus the `createVenv` / `pipInstall` messages
//! of `EditorPanel.ts` ([`actions`]).
//!
//! Interpreters come from the IDE's Python SDKs and the project's virtual environments
//! ([`interpreters`]); launching never probes: the executable is derived from `pythonPath`.
//! Debugging: the tree's Debug runs `python <vmArgs> -m debugpy --listen 127.0.0.1:<debugPort>`
//! (`prepareLaunch({ debug: true })`, without `--wait-for-client`: the user attaches); the IDE's
//! Debug attaches to the first Python process of a plain run. Not ported: the pip proxy probe
//! (`detectPipProxy`, the build-tool settings panel) and `checkDependencies.ts` (a pre-flight of
//! the debug/run service, not part of the adapter's contract).

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::java_shared::args_of;
use super::java_shared::fs::Fs;
use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::EditorActions;
use crate::launch::{debug_port, DebugKind, LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::util::shell::Word;
use crate::vars::{resolve, split_args, VarCtx};

pub mod actions;
pub mod entry;
pub mod frameworks;
pub mod interpreters;

use entry::{AsgiApp, EntryPoints};
use frameworks::{FrameworkHit, MTarget};

pub struct Python;

/// The field whose options stream in (the spinner of the form).
const PYTHON_FIELD: &str = "typeOptions.pythonPath";

const LAUNCH_MODES: [&str; 5] = ["script", "module", "framework", "pytest", "custom"];

fn entry_points_json(e: &EntryPoints) -> Value {
    json!({
        "scripts": e.scripts.iter().map(|s| json!({"relativePath": s})).collect::<Vec<_>>(),
        "modules": e.modules.iter().map(|m| json!({"dotted": m})).collect::<Vec<_>>(),
    })
}

fn frameworks_json(f: &[FrameworkHit]) -> Value {
    Value::Array(f.iter().map(|h| json!({"name": h.name, "source": h.source})).collect())
}

fn asgi_json(a: &[AsgiApp]) -> Value {
    Value::Array(a.iter().map(|a| json!({"module": a.module, "attr": a.attr, "ref": a.reference(), "framework": a.framework})).collect())
}

/// `pickFrameworkCommandDefault`: a command naming the project's own app beats the static
/// boilerplate, which is almost never right for a real project.
fn pick_framework_command_default(primary: &str, apps: &[AsgiApp], manage_py: Option<&str>) -> String {
    let fallback = frameworks::commands(primary).first().copied().unwrap_or("").to_string();
    if primary.is_empty() {
        return fallback;
    }
    if primary == "django" {
        if let Some(mp) = manage_py {
            // `manage.py runserver` loads DJANGO_SETTINGS_MODULE, which `python -m django` does not.
            return format!("{mp} runserver");
        }
    }
    match (primary, apps.iter().find(|a| a.framework == primary)) {
        ("fastapi" | "starlette", Some(a)) => format!("{} --reload", a.reference()),
        ("flask", Some(a)) => format!("--app {} run", a.module),
        ("celery", Some(a)) => format!("-A {} worker --loglevel=info", a.module),
        _ => fallback,
    }
}

impl Adapter for Python {
    fn kind(&self) -> &'static str {
        "python"
    }

    fn label(&self) -> &'static str {
        "Python"
    }

    /// `detect()`: the defaults only; entry points, frameworks and interpreters stream in
    /// ([`Adapter::detect_slow`]).
    fn detect(&self, _project: &Project, _folder: &str) -> Detection {
        Detection {
            defaults: json!({
                "type": "python",
                "typeOptions": {
                    "launchMode": "script",
                    "pythonPath": "",
                    "scriptPath": "",
                    "moduleName": "",
                    "framework": "",
                    "frameworkCommand": "",
                    "pytestArgs": "",
                    "customArgs": "",
                    "buildRoot": "",
                }
            }),
            context: json!({"pythons": [], "entryPoints": {"scripts": [], "modules": []}, "frameworks": []}),
            pending: vec![PYTHON_FIELD.to_string()],
        }
    }

    /// `detectStreaming`: entry points, frameworks, app instances and the port first, then the
    /// interpreters (paths, then versions).
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        let mut budget = entry::ReadBudget::new();
        let entry_points = entry::find_entry_points(&fs, &dir, &mut budget);
        let found_frameworks = frameworks::detect_frameworks(&fs, &dir);
        let asgi_apps = entry::find_asgi_apps(&fs, &dir, &mut budget);
        let manage_py = entry::find_django_project(&fs, &dir);
        let primary = found_frameworks.first().map_or("", |f| f.name);
        let port = entry::detect_python_port(&fs, &dir, primary);
        let mut context = json!({
            "entryPoints": entry_points_json(&entry_points),
            "frameworks": frameworks_json(&found_frameworks),
            "asgiApps": asgi_json(&asgi_apps),
            "djangoProject": manage_py.as_ref().map_or(Value::Null, |m| json!({"managePy": m})),
        });
        let mut defaults = json!({});
        if let Some(port) = port {
            context["detectedPort"] = json!(port);
            defaults["port"] = json!(port);
        }
        if !primary.is_empty() {
            let command = pick_framework_command_default(primary, &asgi_apps, manage_py.as_deref());
            let mut to = json!({"framework": primary});
            if !command.is_empty() {
                to["frameworkCommand"] = json!(command);
            }
            defaults["typeOptions"] = to;
        }
        emit(StreamingPatch {
            context_patch: context,
            defaults_patch: defaults.as_object().is_some_and(|d| !d.is_empty()).then_some(defaults),
            resolved: vec![],
        });

        let found = interpreters::detect_pythons(project, &fs, &dir);
        host::log(LogLevel::Debug, &format!("python: {} interpreter(s)", found.len()));
        emit(StreamingPatch {
            context_patch: json!({"pythons": found.iter().map(interpreters::Interp::path_only).collect::<Vec<_>>()}),
            defaults_patch: found.first().map(|i| json!({"typeOptions": {"pythonPath": i.path}})),
            resolved: vec![],
        });
        if found.is_empty() {
            emit(StreamingPatch { context_patch: json!({}), defaults_patch: None, resolved: vec![PYTHON_FIELD.to_string()] });
            return;
        }
        let enriched: Vec<Value> = interpreters::probe_versions(project, &found).iter().map(interpreters::Interp::to_json).collect();
        emit(StreamingPatch { context_patch: json!({"pythons": enriched}), defaults_patch: None, resolved: vec![PYTHON_FIELD.to_string()] });
    }

    /// `PythonLaunchModeSchema` and `PythonFrameworkSchema`.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let mut errors = Vec::new();
        let mode = cfg.opt("launchMode").and_then(Value::as_str).unwrap_or("");
        if !LAUNCH_MODES.contains(&mode) {
            errors.push(FieldError { field_key: "typeOptions.launchMode".into(), message: "Launch mode must be script, module, framework, pytest or custom".into() });
        }
        let framework = cfg.opt_str("framework");
        if !framework.is_empty() && !frameworks::framework_names().any(|f| f == framework) {
            errors.push(FieldError { field_key: "typeOptions.framework".into(), message: format!("Unknown framework \"{framework}\"") });
        }
        errors
    }

    /// `buildPythonCommand`: `<python> <interpreter args> <mode args>`, in the project directory.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let p = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
        let program = interpreters::program(cfg.opt_str("pythonPath"), &vars);
        let mut args = args_of(cfg.vm_args(), &vars);
        let program_args = || args_of(cfg.program_args(), &vars);
        match cfg.opt("launchMode").and_then(Value::as_str).unwrap_or("") {
            "script" => {
                let script = cfg.opt_str("scriptPath");
                if script.trim().is_empty() {
                    return Err("Python: script launch mode selected but no script picked. Pick a script in the form, or switch to module / framework / custom mode.".into());
                }
                args.push(resolve(script, &vars));
                args.extend(program_args());
            }
            "module" => {
                let module = cfg.opt_str("moduleName");
                if module.trim().is_empty() {
                    return Err("Python: module launch mode selected but no module given. Enter a dotted module name, or switch to script / framework / custom mode.".into());
                }
                args.push(Word::lit("-m"));
                args.push(resolve(module, &vars));
                args.extend(program_args());
            }
            "framework" => {
                args.extend(framework_invocation(cfg.opt_str("framework"), cfg.opt_str("frameworkCommand"), &vars)?);
                args.extend(program_args());
            }
            "pytest" => {
                args.extend([Word::lit("-m"), Word::lit("pytest")]);
                args.extend(args_of(cfg.opt_str("pytestArgs"), &vars));
            }
            "custom" => args.extend(args_of(cfg.opt_str("customArgs"), &vars)),
            other => return Err(format!("unknown Python launch mode \"{other}\" (expected script, module, framework, pytest or custom)")),
        }
        Ok(LaunchSpec { cwd: Word::lit(&project_dir), env: vec![], path_prepend: vec![], program, args, files: vec![], on_exit: None })
    }

    fn debugger(&self, cfg: &RunConfig) -> Option<DebugKind> {
        Some(DebugKind::Python { port: debug_port(cfg, 5678) })
    }

    /// `-m debugpy --listen 127.0.0.1:<port>` after the interpreter flags (debugpy must be
    /// installed in the interpreter). The IDE's Debug needs no branch: it attaches to a plain run.
    fn debug_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: ctx.platform.join(&ctx.root, cfg.project_path()), platform: ctx.platform };
        let at = args_of(cfg.vm_args(), &vars).len();
        Some(self.launch(cfg, ctx).map(|mut spec| {
            let listen = format!("127.0.0.1:{}", debug_port(cfg, 5678));
            spec.args.splice(at..at, [Word::lit("-m"), Word::lit("debugpy"), Word::lit("--listen"), Word::lit(&listen)]);
            spec
        }))
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&actions::ACTIONS)
    }
}

/// `frameworkInvocation`: the `-m` form of a framework command. A command that starts with a
/// `*.py` script (`manage.py runserver`) runs the script itself.
fn framework_invocation(framework: &str, command: &str, vars: &VarCtx) -> Result<Vec<Word>, String> {
    let raw = split_args(command);
    if framework.is_empty() {
        return Err("Python: framework launch mode selected but no framework picked. Pick a framework in the form, or switch to script / module / custom mode.".into());
    }
    let words = |tokens: &[String]| tokens.iter().map(|t| resolve(t, vars)).collect::<Vec<_>>();
    if raw.first().is_some_and(|c| c.ends_with(".py")) {
        return Ok(words(&raw));
    }
    Ok(match frameworks::m_target(framework) {
        MTarget::Passthrough => words(&raw),
        MTarget::Module(m) => [vec![Word::lit("-m"), Word::lit(m)], words(&raw)].concat(),
        MTarget::Unknown => [vec![Word::lit("-m"), Word::lit(framework)], words(&raw)].concat(),
    })
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_actions;
#[cfg(test)]
mod tests_detect;
#[cfg(test)]
mod tests_parsers;
