//! Maven Goal: `mvn <phases and goals>`.
//! Port of `src/adapters/maven-goal/MavenGoalAdapter.ts` (detect, detectStreaming, buildCommand,
//! prepareLaunch), `discoverMavenGoals.ts`, the `buildCwd` of `ExecutionService.ts` (this type runs
//! in the project path; `buildRoot` only locates the pom the goal list is read from) and the
//! `loadTasks` message of `EditorPanel.ts` (the Maven button sends the same message as the Gradle
//! one). Discovery runs `mvn help:describe` per plugin behind `host::start` under a progress task;
//! see `discover.rs`. Not ported: the Maven download button.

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

use crate::adapters::java_shared::discover::{failure_replies, schema_update, shown_program, DiscoverError};
use crate::adapters::java_shared::fs::{find_maven_root, BuildTool, Fs};
use crate::adapters::java_shared::{args_of, config_of, java_env, maven_program, not_open_reply, path_word, stream_tool_installs, validate_project_path_reply};

pub struct MavenGoal;

const JDK_FIELD: &str = "typeOptions.jdkPath";
const MAVEN_FIELD: &str = "typeOptions.mavenPath";

/// Type options (`MavenGoalTypeOptionsSchema`).
struct Opts {
    goal: String,
    jdk_path: String,
    maven_path: String,
    build_root: String,
    color_output: bool,
}

fn opts(cfg: &RunConfig) -> Opts {
    Opts {
        goal: cfg.opt_str("goal").to_string(),
        jdk_path: cfg.opt_str("jdkPath").to_string(),
        maven_path: cfg.opt_str("mavenPath").to_string(),
        build_root: cfg.opt_str("buildRoot").to_string(),
        color_output: cfg.opt_bool("colorOutput"),
    }
}

fn not_detected() -> Detection {
    Detection { defaults: json!({"type": "maven-goal", "typeOptions": {"goal": "", "colorOutput": true}}), context: json!({}), pending: vec![] }
}

impl Adapter for MavenGoal {
    fn kind(&self) -> &'static str {
        "maven-goal"
    }

    fn label(&self) -> &'static str {
        "Maven Goal"
    }

    fn needs_folder_pick(&self) -> bool {
        false
    }

    /// `detect()` from the project's own files; installed JDKs and Maven installs stream in later.
    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        if !fs.exists(&fs.child(&dir, "pom.xml")) {
            return not_detected();
        }
        let build_root = find_maven_root(&fs, &dir);
        host::log(LogLevel::Info, &format!("Maven Goal detect: buildRoot={build_root}"));
        let defaults = json!({
            "type": "maven-goal",
            "typeOptions": {
                "goal": "",
                "jdkPath": "",
                "mavenPath": "",
                "buildRoot": if build_root == dir { "" } else { build_root.as_str() },
                "colorOutput": true,
            }
        });
        let context = json!({
            "jdks": [],
            "mavenInstalls": [],
            "buildRoot": build_root,
            // Populated on demand by the `loadTasks` action.
            "loadedGoals": [],
        });
        Detection { defaults, context, pending: vec![JDK_FIELD.into(), MAVEN_FIELD.into()] }
    }

    /// The probes of `detectStreaming`: JDK paths, then their versions, then Maven installs.
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        if !fs.exists(&fs.child(&fs.abs(folder), "pom.xml")) {
            return;
        }
        stream_tool_installs(project, BuildTool::Maven, JDK_FIELD, MAVEN_FIELD, emit);
    }

    /// `MavenGoalTypeOptionsSchema`: a goal is required.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        if opts(cfg).goal.trim().is_empty() {
            return vec![FieldError { field_key: "typeOptions.goal".into(), message: "goal is required — at least one Maven phase or goal".into() }];
        }
        vec![]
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
        Ok(LaunchSpec {
            cwd: Word::lit(&project_dir),
            env,
            path_prepend,
            program: maven_program(&o.maven_path, &vars),
            args: args_of(&o.goal, &vars),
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
            "loadTasks" => load_goals(&project, msg, session),
            _ => validate_project_path_reply(&project, msg),
        })
    }
}

const LABEL: &str = "Maven phases & plugin goals";

/// `loadTasks` for Maven: the pom's plugins probed with `mvn help:describe`, with the form's Maven
/// and JDK; the goals join the context the form is built from.
fn load_goals(project: &Project, msg: &Value, session: &mut EditorSession) -> Vec<Value> {
    let cfg = match config_of(msg, "maven-goal") {
        Ok(c) => c,
        Err(e) => return failure_replies(session, LABEL, &DiscoverError::Failed(e)),
    };
    let o = opts(&cfg);
    let p = platform::current();
    let root = project.root().unwrap_or_default();
    let project_dir = p.join(&root, cfg.project_path());
    let vars = VarCtx { workspace_folder: root, cwd: project_dir.clone(), platform: p };
    // The pom's directory: the build root when set, else the project path (`projectRoot` of the TS code).
    let (pom_dir, cwd) = if o.build_root.is_empty() {
        (project_dir.clone(), Word::lit(&project_dir))
    } else {
        let w = path_word(&o.build_root, &vars);
        (crate::adapters::java_shared::literal(&w).unwrap_or_else(|| o.build_root.clone()), w)
    };
    let (env, path_prepend) = java_env(&o.jdk_path, &vars);
    let tool = discover::Tool { program: maven_program(&o.maven_path, &vars), cwd, env, path_prepend };
    host::log(LogLevel::Info, &format!("Load {LABEL}: \"{}\" — parsing pom.xml at {pom_dir} and probing plugins via {}", cfg.name(), shown_program(&tool.program, p)));
    let result = {
        let task = host::begin_task("Loading Maven phases & plugin goals", true);
        discover::discover_goals(project, &pom_dir, &tool, &task, discover::Limits::default())
    };
    let goals = match result {
        Ok(g) => g,
        Err(e) => return failure_replies(session, LABEL, &e),
    };
    let n = goals.len();
    host::log(LogLevel::Info, &format!("Load {LABEL}: {n} entries (lifecycle phases + plugin goals)"));
    session.merge_context(&json!({"loadedGoals": goals}));
    host::notify(
        NotificationLevel::Info,
        "Run Configurations",
        &format!("Loaded {n} Maven entr{} (lifecycle phases + plugin goals).", if n == 1 { "y" } else { "ies" }),
    );
    vec![schema_update(session)]
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_discover;
