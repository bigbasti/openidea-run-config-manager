//! Spring Boot: `mvn spring-boot:run`, `gradle bootRun` or `java -cp … MainClass`.
//! Port of `src/adapters/spring-boot/SpringBootAdapter.ts` (detect, detectStreaming, buildCommand,
//! prepareLaunch with debug and monitoring), the `buildCwd` and rebuild watcher of
//! `ExecutionService.ts`, and the Spring Boot messages of `EditorPanel.ts` (`recomputeClasspath`,
//! `detectPort`, `validateProjectPath`).

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{debug_port, gradle_agent_init_script, jvm_extras, side_file, DebugKind, LaunchCtx, LaunchSpec, Variant};
use crate::model::RunConfig;
use crate::util::shell::Word;
use crate::vars::{resolve, VarCtx};

pub mod detect;
pub mod profiles;

pub use crate::adapters::java_shared::{build_path, build_tools, classpath, jdks, main_classes};
use crate::adapters::java_shared::{not_open_reply, recompute_classpath_reply, stream_installs, validate_project_path_reply, args_of, gradle_program, gradle_watch, java_env, java_program, joined, literal, maven_program, path_word, prefixed};

use detect::{BuildTool, Fs};

pub struct SpringBoot;

/// `COLORED_LOG_PATTERN` of `SpringBootAdapter.ts`: no-break spaces, since the JVM splits
/// `JAVA_TOOL_OPTIONS` at ASCII whitespace.
pub(crate) const COLORED_LOG_PATTERN: &str = "%clr(%d{yyyy-MM-dd\\'T\\'HH:mm:ss.SSS}){faint}\u{a0}%clr(%5p)\u{a0}%clr([%t]){faint}\u{a0}%clr(%-40.40logger{39}){cyan}\u{a0}%clr(:){faint}\u{a0}%clr(%replace(%m){'(/[a-zA-Z0-9/._-]+)','\u{1b}[94m$1\u{1b}[0m'})\u{a0}%n%wEx";

const LAUNCH_MODES: [&str; 3] = ["maven", "gradle", "java-main"];
use crate::adapters::java_shared::WRAPPER;

/// Fields whose options stream in after the form opens (the form's spinners).
const JDK_FIELD: &str = "typeOptions.jdkPath";
const GRADLE_FIELD: &str = "typeOptions.gradlePath";
const MAVEN_FIELD: &str = "typeOptions.mavenPath";

/// Type options, read with the defaults of `migrateSpringBoot.ts` so legacy entries keep working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opts {
    pub launch_mode: String,
    pub build_tool: String,
    pub gradle_command: String,
    pub profiles: String,
    pub main_class: String,
    pub classpath: String,
    pub jdk_path: String,
    pub module: String,
    pub gradle_path: String,
    pub maven_path: String,
    pub build_root: String,
    pub rebuild_on_save: bool,
    pub color_output: bool,
    pub recompute_classpath_on_run: bool,
}

pub fn opts(cfg: &RunConfig) -> Opts {
    let s = |k: &str| cfg.opt(k).and_then(Value::as_str).map(str::to_string);
    let launch_mode = s("launchMode").or_else(|| s("buildTool")).unwrap_or_else(|| "maven".into());
    let build_tool = s("buildTool").unwrap_or_else(|| if launch_mode == "gradle" { "gradle".into() } else { "maven".into() });
    Opts {
        gradle_command: s("gradleCommand").unwrap_or_else(|| WRAPPER.into()),
        profiles: cfg.opt_str("profiles").to_string(),
        main_class: cfg.opt_str("mainClass").to_string(),
        classpath: cfg.opt_str("classpath").to_string(),
        jdk_path: cfg.opt_str("jdkPath").to_string(),
        module: cfg.opt_str("module").to_string(),
        gradle_path: cfg.opt_str("gradlePath").to_string(),
        maven_path: cfg.opt_str("mavenPath").to_string(),
        build_root: cfg.opt_str("buildRoot").to_string(),
        rebuild_on_save: cfg.opt_bool("rebuildOnSave"),
        color_output: cfg.opt_bool("colorOutput"),
        recompute_classpath_on_run: cfg.opt_bool("recomputeClasspathOnRun"),
        launch_mode,
        build_tool,
    }
}

/// `cfg` with another `typeOptions.classpath`.
fn with_classpath(cfg: &RunConfig, classpath: &str) -> Result<RunConfig, String> {
    let mut v = cfg.to_value();
    v["typeOptions"]["classpath"] = json!(classpath);
    RunConfig::from_value(v)
}

// ---- detection ----

fn not_detected() -> Detection {
    Detection { defaults: json!({"type": "spring-boot", "typeOptions": {"profiles": ""}}), context: json!({}), pending: vec![] }
}

fn spring_info(fs: &Fs, folder: &str) -> Option<detect::SpringBootInfo> {
    detect::read_spring_boot_info(fs, folder).filter(|i| i.has_spring_boot_application)
}

impl Adapter for SpringBoot {
    fn kind(&self) -> &'static str {
        "spring-boot"
    }

    fn label(&self) -> &'static str {
        "Spring Boot"
    }

    /// `detect()` from the project's own files; installed JDKs and build tools stream in later.
    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        let Some(info) = spring_info(&fs, &dir) else { return not_detected() };
        let bt = info.build_tool;
        let main_classes = main_classes::find_main_classes(&fs, &dir);
        let gradle_command = detect::detect_gradle_command(&fs, &dir);
        let build_root = match bt {
            BuildTool::Gradle => detect::find_gradle_root(&fs, &dir),
            BuildTool::Maven => detect::find_maven_root(&fs, &dir),
        };
        let profiles = profiles::find_spring_profiles(&fs, &dir);
        // Multi-module projects often declare devtools once at the reactor / root level.
        let has_dev_tools = detect::has_spring_boot_devtools(&fs, &dir) || detect::has_spring_boot_devtools(&fs, &build_root);
        let has_custom_logback = detect::has_custom_logback(&fs, &dir);
        // The wrapper of the build root (not the sub-module) wins.
        let gradle_command = if bt == BuildTool::Gradle && fs.exists(&fs.child(&build_root, "gradlew")) { WRAPPER } else { gradle_command };
        let classpath = detect::suggest_classpath(bt, fs.platform);
        let mut defaults = json!({
            "type": "spring-boot",
            "typeOptions": {
                "launchMode": bt.as_str(),
                "buildTool": bt.as_str(),
                "gradleCommand": gradle_command,
                "profiles": "",
                "mainClass": main_classes.first().map_or("", |m| m.fqn.as_str()),
                "classpath": classpath,
                "jdkPath": "",
                "module": "",
                "gradlePath": "",
                "mavenPath": "",
                "buildRoot": if build_root == dir { "" } else { build_root.as_str() },
            }
        });
        if let Some(port) = detect::detect_spring_boot_port(&fs, &dir, None) {
            defaults["port"] = json!(port);
        }
        host::log(
            LogLevel::Info,
            &format!("Spring Boot detect: buildTool={}, mainClasses={}, profiles={}, buildRoot={build_root}", bt.as_str(), main_classes.len(), profiles.len()),
        );
        let context = json!({
            "buildTool": bt.as_str(),
            "gradleCommand": gradle_command,
            "mainClasses": main_classes.iter().map(main_classes::MainClass::to_json).collect::<Vec<_>>(),
            "jdks": [],
            "gradleInstalls": [],
            "mavenInstalls": [],
            "buildRoot": build_root,
            "profiles": profiles,
            "hasDevTools": has_dev_tools,
            "hasCustomLogback": has_custom_logback,
            "classpath": classpath,
        });
        Detection { defaults, context, pending: vec![JDK_FIELD.into(), GRADLE_FIELD.into(), MAVEN_FIELD.into()] }
    }

    /// The probes of `detectStreaming`: JDK paths, then their versions, then Gradle / Maven installs.
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        if spring_info(&fs, &fs.abs(folder)).is_none() {
            return;
        }
        stream_installs(project, JDK_FIELD, GRADLE_FIELD, MAVEN_FIELD, emit);
    }

    /// `SpringBootTypeOptionsSchema`: the enums and the `java-main` refinements.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let o = opts(cfg);
        let mut errors = Vec::new();
        let mut err = |k: &str, m: &str| errors.push(FieldError { field_key: format!("typeOptions.{k}"), message: m.to_string() });
        if !LAUNCH_MODES.contains(&o.launch_mode.as_str()) {
            err("launchMode", "Launch mode must be maven, gradle or java-main");
        }
        if !["maven", "gradle"].contains(&o.build_tool.as_str()) {
            err("buildTool", "Build tool must be maven or gradle");
        }
        if ![WRAPPER, "gradle"].contains(&o.gradle_command.as_str()) {
            err("gradleCommand", "Gradle command must be ./gradlew or gradle");
        }
        if o.launch_mode == "java-main" {
            if o.main_class.trim().is_empty() {
                err("mainClass", "mainClass is required for java-main launch");
            }
            if o.classpath.trim().is_empty() {
                err("classpath", "classpath is required for java-main launch");
            }
        }
        errors
    }

    /// `buildCommand` + `prepareLaunch` + `buildCwd`.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        launch(cfg, ctx, &[])
    }

    fn debugger(&self, cfg: &RunConfig) -> Option<DebugKind> {
        Some(DebugKind::Jvm { port: debug_port(cfg, 5005) })
    }

    /// `prepareLaunch({ debug: true })`: the JDWP agent reaches the application JVM only, through
    /// `-Dspring-boot.run.jvmArguments` (Maven), a `bootRun` init script (Gradle) or the `java`
    /// command line (java-main).
    fn debug_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        self.variant_launch(cfg, ctx, Variant::DEBUG)
    }

    /// `prepareLaunch({ debug, monitor })`: the agent and / or the JMX flags take the same way.
    /// The network agent (`-javaagent:…=port=…,id=…,mask=1`) joins them the same way.
    fn variant_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx, v: Variant) -> Option<Result<LaunchSpec, String>> {
        let mut extra = jvm_extras(v, debug_port(cfg, 5005));
        if let Some(port) = v.net_port {
            match crate::netmon::agent_arg(cfg.id(), port) {
                Ok(arg) => extra.push(arg),
                Err(e) => return Some(Err(e)),
            }
        }
        Some(launch(cfg, ctx, &extra))
    }

    fn monitorable(&self, _cfg: &RunConfig) -> bool {
        true
    }

    fn net_monitorable(&self, _cfg: &RunConfig) -> bool {
        true
    }

    /// `startRebuildWatcher`: `gradle -t --console=plain :<module>:classes :<module>:processResources`
    /// in the build root, when `shouldStartWatcher` (rebuildOnSave, gradle or java-main).
    fn watch_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<LaunchSpec> {
        let o = opts(cfg);
        if !o.rebuild_on_save || !(o.launch_mode == "gradle" || o.launch_mode == "java-main") {
            return None;
        }
        let p = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
        Some(gradle_watch(&o.gradle_command, &o.gradle_path, &o.jdk_path, &o.build_root, &project_dir, &vars))
    }

    /// "Recompute classpath on each run" (java-main): the fresh classpath for this launch.
    fn prepare(&self, project: &Project, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<Option<RunConfig>, String> {
        let o = opts(cfg);
        if o.launch_mode != "java-main" || !o.recompute_classpath_on_run {
            return Ok(None);
        }
        host::log(LogLevel::Info, &format!("Spring Boot: recomputing the classpath of \"{}\" before the run", cfg.name()));
        let fresh = classpath::recompute_classpath(project, cfg, &ctx.ide_id).map_err(|e| {
            format!("\"Recompute classpath on each run\" failed for \"{}\": {e}. The saved classpath is used for this run.", cfg.name())
        })?;
        with_classpath(cfg, &fresh).map(Some)
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

/// The launch of `cfg`; `extra`: JVM options for the application JVM only (the JDWP agent, the JMX
/// flags of a monitored run).
fn launch(cfg: &RunConfig, ctx: &LaunchCtx, extra: &[String]) -> Result<LaunchSpec, String> {
    let o = opts(cfg);
    if !LAUNCH_MODES.contains(&o.launch_mode.as_str()) {
        return Err(format!("unknown launch mode \"{}\" (expected maven, gradle or java-main)", o.launch_mode));
    }
    let p = ctx.platform;
    let project_dir = p.join(&ctx.root, cfg.project_path());
    let build_mode = o.launch_mode != "java-main";
    let has_build_root = !o.build_root.trim().is_empty();
    // `buildCwd`: Maven / Gradle run from the build root when one is set.
    let pre = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
    let cwd = if build_mode && has_build_root { path_word(&o.build_root, &pre) } else { Word::lit(&project_dir) };
    let vars = VarCtx { cwd: literal(&cwd).unwrap_or_else(|| project_dir.clone()), ..pre };

    let (mut env, path_prepend) = java_env(&o.jdk_path, &vars);
    let mut tool_opts: Vec<Word> = Vec::new();
    if o.color_output {
        for (k, v) in [("FORCE_COLOR", "1"), ("CLICOLOR_FORCE", "1"), ("SPRING_OUTPUT_ANSI_ENABLED", "ALWAYS")] {
            env.push((k.to_string(), Word::lit(v)));
        }
        tool_opts.push(Word::lit("-Dspring.output.ansi.enabled=ALWAYS"));
        tool_opts.push(Word::lit(&format!("-Dlogging.pattern.console={COLORED_LOG_PATTERN}")));
    }
    let vm = cfg.vm_args().trim();
    if o.launch_mode == "gradle" && !vm.is_empty() {
        // `bootRun` has no vmArgs channel; the forked JVM honours JAVA_TOOL_OPTIONS.
        tool_opts.push(resolve(vm, &vars));
    }
    if !tool_opts.is_empty() {
        env.push(("JAVA_TOOL_OPTIONS".to_string(), joined(tool_opts, " ")));
    }

    let mut files = Vec::new();
    let profiles = o.profiles.trim();
    let program_args = args_of(cfg.program_args(), &vars);
    let (program, args) = match o.launch_mode.as_str() {
        "maven" => {
            let mut args = vec![Word::lit("spring-boot:run")];
            if !profiles.is_empty() {
                args.push(prefixed("-Dspring-boot.run.profiles=", resolve(profiles, &vars)));
            }
            if !program_args.is_empty() {
                args.push(prefixed("-Dspring-boot.run.arguments=", joined(program_args, " ")));
            }
            // The forked application JVM's flags; the agent joins them (never MAVEN_OPTS, which
            // would make the Maven JVM bind the port first).
            let mut jvm: Vec<Word> = Vec::new();
            if !vm.is_empty() {
                jvm.push(resolve(vm, &vars));
            }
            // Plexus splits `jvmArguments` on spaces outside double quotes (backslashes are literal):
            // an argument with a space (the agent jar under "Application Support") is quoted.
            jvm.extend(extra.iter().map(|a| Word::lit(&quote_for_maven_jvm_arguments(a))));
            if !jvm.is_empty() {
                args.push(prefixed("-Dspring-boot.run.jvmArguments=", joined(jvm, " ")));
            }
            (maven_program(&o.maven_path, &vars), args)
        }
        "gradle" => {
            // Multi-module: scope bootRun to the chosen module (`:api:bootRun`).
            let prefix = if has_build_root { literal(&cwd).map(|r| detect::gradle_module_prefix(&r, &project_dir)).unwrap_or_default() } else { String::new() };
            let task = if prefix.is_empty() { "bootRun".to_string() } else { format!("{prefix}:bootRun") };
            let mut args = Vec::new();
            if !extra.is_empty() {
                // An init script gives the agent to bootRun's JVM only (JAVA_TOOL_OPTIONS would
                // reach the daemon too, which then binds the port first).
                let script = side_file(ctx, ".debug.gradle")?;
                files.push((script.clone(), gradle_agent_init_script("it.name == 'bootRun'", extra)));
                args.extend([Word::lit("--init-script"), Word::lit(&script)]);
            }
            args.push(Word::lit(&task));
            let mut run_args = Vec::new();
            if !profiles.is_empty() {
                run_args.push(prefixed("--spring.profiles.active=", resolve(profiles, &vars)));
            }
            run_args.extend(program_args);
            if !run_args.is_empty() {
                args.push(prefixed("--args=", joined(run_args, " ")));
            }
            (gradle_program(&o.gradle_command, &o.gradle_path, &vars), args)
        }
        _ => {
            let java = java_program(&o.jdk_path, &vars);
            let mut args: Vec<Word> = extra.iter().map(|a| Word::lit(a)).collect();
            args.extend(args_of(cfg.vm_args(), &vars));
            let cp = o.classpath.trim();
            if !cp.is_empty() {
                // One argument of the script however long it is: it never reaches the IDE.
                args.push(Word::lit("-cp"));
                args.push(resolve(cp, &vars));
            }
            if !profiles.is_empty() {
                args.push(prefixed("-Dspring.profiles.active=", resolve(profiles, &vars)));
            }
            args.push(resolve(&o.main_class, &vars));
            args.extend(program_args);
            (java, args)
        }
    };
    Ok(LaunchSpec { cwd, env, path_prepend, program, args, files, on_exit: None })
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "recomputeClasspath" | "detectPort" | "validateProjectPath") {
            return None;
        }
        let Some(project) = session.project() else {
            return Some(not_open_reply());
        };
        Some(match cmd {
            "recomputeClasspath" => recompute_classpath_reply(&project, msg, "spring-boot"),
            "detectPort" => {
                let cfg = msg.get("config").cloned().unwrap_or_default();
                let rel = cfg.get("projectPath").and_then(Value::as_str).unwrap_or("");
                let profiles = cfg.pointer("/typeOptions/profiles").and_then(Value::as_str);
                let fs = Fs::new(&project);
                match detect::detect_spring_boot_port(&fs, &fs.abs(rel), profiles) {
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

/// `quoteForMavenJvmArguments`: Plexus `translateCommandline` groups a quoted token; backslashes
/// are literal, so only whitespace needs the quotes.
pub(crate) fn quote_for_maven_jvm_arguments(arg: &str) -> String {
    if arg.chars().any(char::is_whitespace) {
        format!("\"{arg}\"")
    } else {
        arg.to_string()
    }
}
