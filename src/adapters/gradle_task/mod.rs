//! Gradle Task: `gradle --console=plain <tasks>`.
//! Port of `src/adapters/gradle-task/GradleTaskAdapter.ts` (detect, detectStreaming, buildCommand,
//! prepareLaunch), `discoverGradleTasks.ts`, the `buildCwd` of `ExecutionService.ts` (this type runs
//! in the project path; `buildRoot` only scopes the task listing) and the `loadTasks` message of
//! `EditorPanel.ts`.
//!
//! The listing runs the build tool behind `host::start` under a progress task (`crate::proc`): a
//! Gradle that starts its daemon cold needs well over the 60 s budget of a blocking call, so every
//! poll renews the budget and our own 180 s cap ends it. A timeout is an error in the form, not a
//! crash. Not ported: the Gradle download button and the build-tool proxy settings.

use openidea_plugin::{host, LogLevel, NotificationLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::util::platform;
use crate::util::shell::Word;
use crate::vars::VarCtx;

pub mod discover;

use crate::adapters::java_shared::discover::{failure_replies, run_tool, schema_update, shown_program, tail_of, DiscoverError};
use crate::adapters::java_shared::fs::{detect_gradle_command, find_gradle_root, parent, BuildTool, Fs};
use crate::adapters::java_shared::{args_of, config_of, gradle_program, java_env, not_open_reply, path_word, stream_tool_installs, validate_project_path_reply, WRAPPER};

pub struct GradleTask;

const JDK_FIELD: &str = "typeOptions.jdkPath";
const GRADLE_FIELD: &str = "typeOptions.gradlePath";

/// Our cap on `tasks --all` (the TS timeout was 60 s; a cold daemon on a large build needs more).
pub const LOAD_TIMEOUT_MS: u64 = 180_000;

/// What one form message may carry: the page's whole message must stay well under the host's 1 MiB.
const MAX_REPLY_BYTES: usize = 900_000;

const BUILD_FILES: [&str; 5] = ["build.gradle", "build.gradle.kts", "gradlew", "settings.gradle", "settings.gradle.kts"];
const PARENT_FILES: [&str; 3] = ["settings.gradle", "settings.gradle.kts", "gradlew"];

/// Type options (`GradleTaskTypeOptionsSchema`).
struct Opts {
    task: String,
    gradle_command: String,
    jdk_path: String,
    gradle_path: String,
    build_root: String,
    color_output: bool,
}

fn opts(cfg: &RunConfig) -> Opts {
    Opts {
        task: cfg.opt_str("task").to_string(),
        gradle_command: cfg.opt("gradleCommand").and_then(Value::as_str).unwrap_or(WRAPPER).to_string(),
        jdk_path: cfg.opt_str("jdkPath").to_string(),
        gradle_path: cfg.opt_str("gradlePath").to_string(),
        build_root: cfg.opt_str("buildRoot").to_string(),
        color_output: cfg.opt_bool("colorOutput"),
    }
}

fn not_detected() -> Detection {
    Detection {
        defaults: json!({"type": "gradle-task", "typeOptions": {"task": "", "gradleCommand": WRAPPER, "colorOutput": true}}),
        context: json!({}),
        pending: vec![],
    }
}

/// `hasGradleBuild`: a build file in the folder, or (one level up only) the settings or wrapper of a
/// multi-module project the folder is a module of.
fn has_gradle_build(fs: &Fs, dir: &str) -> bool {
    if fs.has_any(dir, &BUILD_FILES) {
        return true;
    }
    // `parentOf` of the TS code: none for a top-level directory.
    match parent(dir).filter(|p| !p.trim_end_matches(['/', '\\']).is_empty() && !p.ends_with(":\\")) {
        Some(up) => fs.has_any(&up, &PARENT_FILES),
        None => false,
    }
}

impl Adapter for GradleTask {
    fn kind(&self) -> &'static str {
        "gradle-task"
    }

    fn label(&self) -> &'static str {
        "Gradle Task"
    }

    fn needs_folder_pick(&self) -> bool {
        false
    }

    /// `detect()` from the project's own files; installed JDKs and Gradle installs stream in later.
    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        if !has_gradle_build(&fs, &dir) {
            return not_detected();
        }
        let build_root = find_gradle_root(&fs, &dir);
        // The wrapper of the build root (not the module) wins.
        let gradle_command = if fs.exists(&fs.child(&build_root, "gradlew")) { WRAPPER } else { detect_gradle_command(&fs, &dir) };
        host::log(LogLevel::Info, &format!("Gradle Task detect: gradleCommand={gradle_command}, buildRoot={build_root}"));
        let defaults = json!({
            "type": "gradle-task",
            "typeOptions": {
                "task": "",
                "gradleCommand": gradle_command,
                "jdkPath": "",
                "gradlePath": "",
                "buildRoot": if build_root == dir { "" } else { build_root.as_str() },
                "colorOutput": true,
            }
        });
        let context = json!({
            "gradleCommand": gradle_command,
            "jdks": [],
            "gradleInstalls": [],
            "buildRoot": build_root,
            // Populated on demand by the `loadTasks` action.
            "loadedTasks": [],
        });
        Detection { defaults, context, pending: vec![JDK_FIELD.into(), GRADLE_FIELD.into()] }
    }

    /// The probes of `detectStreaming`: JDK paths, then their versions, then Gradle installs.
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        if !has_gradle_build(&fs, &fs.abs(folder)) {
            return;
        }
        stream_tool_installs(project, BuildTool::Gradle, JDK_FIELD, GRADLE_FIELD, emit);
    }

    /// `GradleTaskTypeOptionsSchema`: a task is required, the command is `./gradlew` or `gradle`.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let o = opts(cfg);
        let mut errors = Vec::new();
        let mut err = |k: &str, m: &str| errors.push(FieldError { field_key: format!("typeOptions.{k}"), message: m.to_string() });
        if ![WRAPPER, "gradle"].contains(&o.gradle_command.as_str()) {
            err("gradleCommand", "Gradle command must be ./gradlew or gradle");
        }
        if o.task.trim().is_empty() {
            err("task", "task is required — at least one Gradle task name");
        }
        errors
    }

    /// `buildCommand` + `prepareLaunch` (env) + `buildCwd`.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let o = opts(cfg);
        let p = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
        let (mut env, path_prepend) = java_env(&o.jdk_path, &vars);
        if o.color_output {
            for k in ["FORCE_COLOR", "CLICOLOR_FORCE"] {
                env.push((k.to_string(), Word::lit("1")));
            }
        }
        // `--console=plain`: the daemon's progress bar garbles a terminal that is not a TTY.
        let mut args = vec![Word::lit("--console=plain")];
        args.extend(args_of(&o.task, &vars));
        Ok(LaunchSpec {
            cwd: Word::lit(&project_dir),
            env,
            path_prepend,
            program: gradle_program(&o.gradle_command, &o.gradle_path, &vars),
            args,
            files: vec![],
            on_exit: None,
        })
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "loadTasks" | "validateProjectPath") {
            return None;
        }
        let Some(project) = session.project() else {
            return Some(not_open_reply());
        };
        Some(match cmd {
            "loadTasks" => load_tasks(&project, msg, session),
            _ => validate_project_path_reply(&project, msg),
        })
    }
}

/// The reply to a listing that gave nothing (`tasks.length === 0` of `EditorPanel.ts`).
fn nothing_loaded(session: &EditorSession, detail: &str) -> Vec<Value> {
    host::notify(
        NotificationLevel::Warning,
        "Run Configurations",
        "No Gradle tasks returned. Check the plugin log for details — common causes: wrong build root, Gradle daemon timeout, or the project has no runnable tasks.",
    );
    let message = if detail.is_empty() { "No tasks returned from Gradle. See the plugin log.".to_string() } else { format!("No tasks returned from Gradle {detail}") };
    vec![schema_update(session), json!({"cmd": "error", "message": message})]
}

/// `loadTasks`: `gradle -q --console=plain tasks --all` in the build root (else the project path),
/// with the form's Gradle and JDK; the tasks join the context the form is built from.
fn load_tasks(project: &Project, msg: &Value, session: &mut EditorSession) -> Vec<Value> {
    let cfg = match config_of(msg, "gradle-task") {
        Ok(c) => c,
        Err(e) => return failure_replies(session, "Gradle tasks", &DiscoverError::Failed(e)),
    };
    let o = opts(&cfg);
    let p = platform::current();
    let root = project.root().unwrap_or_default();
    let project_dir = p.join(&root, cfg.project_path());
    let vars = VarCtx { workspace_folder: root, cwd: project_dir.clone(), platform: p };
    let cwd = if o.build_root.is_empty() { Word::lit(&project_dir) } else { path_word(&o.build_root, &vars) };
    let (env, path_prepend) = java_env(&o.jdk_path, &vars);
    let spec = LaunchSpec {
        cwd,
        env,
        path_prepend,
        program: gradle_program(&o.gradle_command, &o.gradle_path, &vars),
        args: ["-q", "--console=plain", "tasks", "--all"].iter().map(|a| Word::lit(a)).collect(),
        files: vec![],
        on_exit: None,
    };
    host::log(LogLevel::Info, &format!("Load Gradle tasks: \"{}\" — running {} tasks --all", cfg.name(), shown_program(&spec.program, p)));
    let output = {
        let task = host::begin_task("Loading Gradle tasks", true);
        run_tool(project, &spec, "Load Gradle tasks", p, &task, LOAD_TIMEOUT_MS)
    };
    let out = match output {
        Ok(o) => o,
        Err(e) => return failure_replies(session, "Gradle tasks", &e),
    };
    if out.status != Some(0) {
        let code = out.status.map_or_else(|| "ended by a signal".to_string(), |c| format!("exit {c}"));
        host::log(LogLevel::Warn, &format!("Gradle tasks: {code}. stderr: {}", tail_of(&out.stderr, 500)));
        let why = out.stderr.trim();
        let detail = if why.is_empty() { format!("({code}).") } else { format!("({code}). {}", tail_of(why, 600).trim()) };
        return nothing_loaded(session, &detail);
    }
    let tasks = discover::parse_tasks_output(&out.stdout);
    host::log(LogLevel::Info, &format!("Load Gradle tasks: discovered {} task(s)", tasks.len()));
    if tasks.is_empty() {
        return nothing_loaded(session, "");
    }
    let total = tasks.len();
    session.merge_context(&json!({"loadedTasks": tasks}));
    let trimmed = fit_tasks(session);
    if trimmed {
        host::notify(
            NotificationLevel::Warning,
            "Run Configurations",
            &format!("Loaded {total} Gradle tasks; the list was trimmed to fit the form. Type any other task name directly."),
        );
    } else {
        host::notify(NotificationLevel::Info, "Run Configurations", &format!("Loaded {total} Gradle task{}.", if total == 1 { "" } else { "s" }));
    }
    vec![schema_update(session)]
}

/// Keeps the form message under [`MAX_REPLY_BYTES`]: descriptions go first, then the tail of the
/// list. Returns whether anything was cut.
fn fit_tasks(session: &mut EditorSession) -> bool {
    let size = |s: &EditorSession| schema_update(s).to_string().len();
    if size(session) <= MAX_REPLY_BYTES {
        return false;
    }
    let tasks = session.context["loadedTasks"].as_array().cloned().unwrap_or_default();
    let bare: Vec<Value> = tasks
        .iter()
        .map(|t| {
            let mut t = t.clone();
            t["description"] = json!("");
            t
        })
        .collect();
    session.context["loadedTasks"] = Value::Array(bare.clone());
    if size(session) <= MAX_REPLY_BYTES {
        return true;
    }
    // Binary search for the longest prefix that fits.
    let (mut lo, mut hi) = (0usize, bare.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        session.context["loadedTasks"] = Value::Array(bare[..mid].to_vec());
        if size(session) <= MAX_REPLY_BYTES {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    session.context["loadedTasks"] = Value::Array(bare[..lo].to_vec());
    true
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_discover;
