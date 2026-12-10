//! Quarkus: `mvn quarkus:dev` or `gradle quarkusDev`.
//! Port of `src/adapters/quarkus/QuarkusAdapter.ts` (detect, detectStreaming, buildCommand,
//! prepareLaunch), `detectQuarkus.ts`, `findQuarkusProfiles.ts`, the `buildCwd` of
//! `ExecutionService.ts` and the `detectPort` / `validateProjectPath` messages of `EditorPanel.ts`.
//!
//! Debugging passes `-Ddebug=<debugPort>` in the debug branches of the launch script only (the TS
//! adapter passed it, and `-DdebugHost=0.0.0.0`, on every run; a plain run here keeps Quarkus's own
//! default). Monitoring adds the JMX flags to `-Djvm.args`. Not ported: the 15 s "optimistic ready"
//! timer (readiness comes from `runs/ready.rs`).

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{debug_port, jmx_flags, DebugKind, LaunchCtx, LaunchSpec, Variant};
use crate::model::RunConfig;
use crate::util::shell::Word;
use crate::vars::{resolve, VarCtx};

pub mod detect;

use crate::adapters::java_shared::fs::{detect_gradle_command, find_gradle_root, find_maven_root, gradle_module_prefix, BuildTool, Fs};
use crate::adapters::java_shared::{args_of, gradle_program, java_env, joined, literal, maven_program, not_open_reply, path_word, prefixed, stream_installs, validate_project_path_reply, WRAPPER};

pub struct Quarkus;

const LAUNCH_MODES: [&str; 2] = ["maven", "gradle"];

/// Fields whose options stream in after the form opens (the form's spinners).
const JDK_FIELD: &str = "typeOptions.jdkPath";
const GRADLE_FIELD: &str = "typeOptions.gradlePath";
const MAVEN_FIELD: &str = "typeOptions.mavenPath";

/// Type options (`QuarkusTypeOptionsSchema`).
struct Opts {
    launch_mode: String,
    build_tool: String,
    gradle_command: String,
    profile: String,
    jdk_path: String,
    gradle_path: String,
    maven_path: String,
    build_root: String,
    color_output: bool,
}

fn opts(cfg: &RunConfig) -> Opts {
    let s = |k: &str| cfg.opt(k).and_then(Value::as_str).map(str::to_string);
    let launch_mode = s("launchMode").or_else(|| s("buildTool")).unwrap_or_else(|| "maven".into());
    Opts {
        build_tool: s("buildTool").unwrap_or_else(|| launch_mode.clone()),
        gradle_command: s("gradleCommand").unwrap_or_else(|| WRAPPER.into()),
        profile: cfg.opt_str("profile").to_string(),
        jdk_path: cfg.opt_str("jdkPath").to_string(),
        gradle_path: cfg.opt_str("gradlePath").to_string(),
        maven_path: cfg.opt_str("mavenPath").to_string(),
        build_root: cfg.opt_str("buildRoot").to_string(),
        color_output: cfg.opt_bool("colorOutput"),
        launch_mode,
    }
}

fn not_detected() -> Detection {
    Detection { defaults: json!({"type": "quarkus", "typeOptions": {"profile": ""}}), context: json!({}), pending: vec![] }
}

impl Adapter for Quarkus {
    fn kind(&self) -> &'static str {
        "quarkus"
    }

    fn label(&self) -> &'static str {
        "Quarkus"
    }

    /// `detect()` from the project's own files; installed JDKs and build tools stream in later.
    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        let Some(info) = detect::read_quarkus_info(&fs, &dir) else { return not_detected() };
        let bt = info.build_tool;
        let gradle_command = detect_gradle_command(&fs, &dir);
        let build_root = match bt {
            BuildTool::Gradle => find_gradle_root(&fs, &dir),
            BuildTool::Maven => find_maven_root(&fs, &dir),
        };
        let profiles = detect::find_quarkus_profiles(&fs, &dir);
        // The wrapper of the build root (not the sub-module) wins.
        let gradle_command = if bt == BuildTool::Gradle && fs.exists(&fs.child(&build_root, "gradlew")) { WRAPPER } else { gradle_command };
        let mut defaults = json!({
            "type": "quarkus",
            "typeOptions": {
                "launchMode": bt.as_str(),
                "buildTool": bt.as_str(),
                "gradleCommand": gradle_command,
                "profile": "",
                "jdkPath": "",
                "module": "",
                "gradlePath": "",
                "mavenPath": "",
                "buildRoot": if build_root == dir { "" } else { build_root.as_str() },
                "debugPort": 5005,
                "colorOutput": true,
            }
        });
        if let Some(port) = detect::detect_quarkus_port(&fs, &dir, None) {
            defaults["port"] = json!(port);
        }
        host::log(
            LogLevel::Info,
            &format!("Quarkus detect: buildTool={}, profiles={}, buildRoot={build_root}", bt.as_str(), profiles.len()),
        );
        let context = json!({
            "buildTool": bt.as_str(),
            "gradleCommand": gradle_command,
            "jdks": [],
            "gradleInstalls": [],
            "mavenInstalls": [],
            "buildRoot": build_root,
            "profiles": profiles,
        });
        Detection { defaults, context, pending: vec![JDK_FIELD.into(), GRADLE_FIELD.into(), MAVEN_FIELD.into()] }
    }

    /// The probes of `detectStreaming`: JDK paths, then their versions, then Gradle / Maven installs.
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        if detect::read_quarkus_info(&fs, &fs.abs(folder)).is_none() {
            return;
        }
        stream_installs(project, JDK_FIELD, GRADLE_FIELD, MAVEN_FIELD, emit);
    }

    /// `QuarkusTypeOptionsSchema`: the enums and the debug port range (there is no `superRefine`).
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let o = opts(cfg);
        let mut errors = Vec::new();
        let mut err = |k: &str, m: &str| errors.push(FieldError { field_key: format!("typeOptions.{k}"), message: m.to_string() });
        if !LAUNCH_MODES.contains(&o.launch_mode.as_str()) {
            err("launchMode", "Launch mode must be maven or gradle");
        }
        if !["maven", "gradle"].contains(&o.build_tool.as_str()) {
            err("buildTool", "Build tool must be maven or gradle");
        }
        if ![WRAPPER, "gradle"].contains(&o.gradle_command.as_str()) {
            err("gradleCommand", "Gradle command must be ./gradlew or gradle");
        }
        if let Some(port) = cfg.opt("debugPort").filter(|v| !v.is_null()) {
            if !port.as_u64().is_some_and(|p| (1..=65535).contains(&p)) {
                err("debugPort", "Debug port must be a whole number between 1 and 65535");
            }
        }
        errors
    }

    /// `buildCommand` + `prepareLaunch` (env) + `buildCwd`.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        launch(cfg, ctx, &[])
    }

    fn debugger(&self, cfg: &RunConfig) -> Option<DebugKind> {
        Some(DebugKind::Jvm { port: debug_port(cfg, 5005) })
    }

    /// Dev mode opens JDWP on `-Ddebug=<port>` in its forked JVM; the build tool's JVM gets no agent.
    fn debug_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        self.variant_launch(cfg, ctx, Variant::DEBUG)
    }

    /// Debug: `-Ddebug=<port>`; monitoring: the JMX flags join `-Djvm.args`, which reaches the
    /// forked dev-mode JVM only (JAVA_TOOL_OPTIONS would make the build tool's JVM bind the port).
    fn variant_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx, v: Variant) -> Option<Result<LaunchSpec, String>> {
        let jmx = v.jmx_port.map(jmx_flags).unwrap_or_default();
        Some(launch(cfg, ctx, &jmx).map(|mut spec| {
            if v.debug {
                spec.args.push(Word::lit(&format!("-Ddebug={}", debug_port(cfg, 5005))));
            }
            spec
        }))
    }

    fn monitorable(&self, _cfg: &RunConfig) -> bool {
        true
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

/// `buildCommand` + `prepareLaunch` (env) + `buildCwd`; `jvm_extra` joins `-Djvm.args`.
fn launch(cfg: &RunConfig, ctx: &LaunchCtx, jvm_extra: &[String]) -> Result<LaunchSpec, String> {
        let o = opts(cfg);
        if !LAUNCH_MODES.contains(&o.launch_mode.as_str()) {
            return Err(format!("unknown launch mode \"{}\" (expected maven or gradle)", o.launch_mode));
        }
        let p = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let has_build_root = !o.build_root.trim().is_empty();
        // `buildCwd`: the build root when one is set.
        let pre = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
        let cwd = if has_build_root { path_word(&o.build_root, &pre) } else { Word::lit(&project_dir) };
        let vars = VarCtx { cwd: literal(&cwd).unwrap_or_else(|| project_dir.clone()), ..pre };

        let (mut env, path_prepend) = java_env(&o.jdk_path, &vars);
        if o.color_output {
            for k in ["FORCE_COLOR", "CLICOLOR_FORCE"] {
                env.push((k.to_string(), Word::lit("1")));
            }
        }

        // `-Dquarkus.args` / `-Djvm.args`: the documented Quarkus channels for the arguments of the
        // application and the flags of the forked dev-mode JVM. The script quotes each argument.
        let mut tail: Vec<Word> = Vec::new();
        let profile = o.profile.trim();
        if !profile.is_empty() {
            tail.push(prefixed("-Dquarkus.profile=", resolve(profile, &vars)));
        }
        let program_args = args_of(cfg.program_args(), &vars);
        if !program_args.is_empty() {
            tail.push(prefixed("-Dquarkus.args=", joined(program_args, " ")));
        }
        let vm = cfg.vm_args().trim();
        let mut jvm: Vec<Word> = Vec::new();
        if !vm.is_empty() {
            jvm.push(resolve(vm, &vars));
        }
        jvm.extend(jvm_extra.iter().map(|a| Word::lit(a)));
        if !jvm.is_empty() {
            tail.push(prefixed("-Djvm.args=", joined(jvm, " ")));
        }

        let (program, mut args) = if o.launch_mode == "maven" {
            (maven_program(&o.maven_path, &vars), vec![Word::lit("quarkus:dev")])
        } else {
            // Multi-module: scope quarkusDev to the chosen module (`:api:quarkusDev`).
            let prefix = if has_build_root { literal(&cwd).map(|r| gradle_module_prefix(&r, &project_dir)).unwrap_or_default() } else { String::new() };
            let task = if prefix.is_empty() { "quarkusDev".to_string() } else { format!("{prefix}:quarkusDev") };
            // `--console=plain`: the daemon's progress bar would garble Quarkus's own dev-mode menu.
            (gradle_program(&o.gradle_command, &o.gradle_path, &vars), vec![Word::lit("--console=plain"), Word::lit(&task)])
        };
        args.extend(tail);
        Ok(LaunchSpec { cwd, env, path_prepend, program, args, files: vec![], on_exit: None })
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "detectPort" | "validateProjectPath") {
            return None;
        }
        let Some(project) = session.project() else {
            return Some(not_open_reply());
        };
        Some(match cmd {
            "detectPort" => {
                let cfg = msg.get("config").cloned().unwrap_or_default();
                let rel = cfg.get("projectPath").and_then(Value::as_str).unwrap_or("");
                let profile = cfg.pointer("/typeOptions/profile").and_then(Value::as_str);
                let fs = Fs::new(&project);
                match detect::detect_quarkus_port(&fs, &fs.abs(rel), profile) {
                    Some(port) => vec![json!({"cmd": "configPatch", "patch": {"port": port}, "force": true})],
                    None => vec![],
                }
            }
            _ => validate_project_path_reply(&project, msg),
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_detect;
#[cfg(test)]
mod tests_support;
