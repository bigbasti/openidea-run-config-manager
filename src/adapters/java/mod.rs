//! Java Application: `mvn exec:java`, `gradle run`, `java -cp … MainClass` and the custom
//! Maven / Gradle command modes. Port of `src/adapters/java/JavaAdapter.ts` and `detectJavaApp.ts`
//! (detect, detectStreaming, buildCommand, prepareLaunch with debug and monitoring), the `buildCwd`
//! of `ExecutionService.ts` and the `recomputeClasspath` / `validateProjectPath` messages of
//! `EditorPanel.ts`. The Java adapter has no rebuild watcher and no recompute-on-run in the TS code.

use std::sync::LazyLock;

use openidea_plugin::{host, LogLevel, Project};
use regex::Regex;
use serde_json::{json, Value};

use super::java_shared::fs::{self, BuildTool, Fs};
use super::java_shared::{
    args_of, gradle_program, java_env, java_program, joined, literal, main_classes, maven_program, not_open_reply, path_word, prefixed,
    recompute_classpath_reply, stream_installs, validate_project_path_reply, BuildOpts, WRAPPER,
};
use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{debug_port, gradle_agent_init_script, jvm_extras, side_file, DebugKind, LaunchCtx, LaunchSpec, Variant};
use crate::model::RunConfig;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, VarCtx};

pub struct Java;

const LAUNCH_MODES: [&str; 5] = ["maven", "gradle", "java-main", "maven-custom", "gradle-custom"];

/// Fields whose options stream in after the form opens (the form's spinners).
const JDK_FIELD: &str = "typeOptions.jdkPath";
const GRADLE_FIELD: &str = "typeOptions.gradlePath";
const MAVEN_FIELD: &str = "typeOptions.mavenPath";
const GRADLE_COMMAND_FIELD: &str = "typeOptions.gradleCommand";
const BUILD_ROOT_FIELD: &str = "typeOptions.buildRoot";
const MAIN_CLASS_FIELD: &str = "typeOptions.mainClass";
const CLASSPATH_FIELD: &str = "typeOptions.classpath";

/// `typeOptions` of a Java configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opts {
    pub launch_mode: String,
    pub main_class: String,
    pub classpath: String,
    pub custom_args: String,
    pub color_output: bool,
    pub build: BuildOpts,
}

pub fn opts(cfg: &RunConfig) -> Opts {
    Opts {
        launch_mode: cfg.opt("launchMode").and_then(Value::as_str).unwrap_or("maven").to_string(),
        main_class: cfg.opt_str("mainClass").to_string(),
        classpath: cfg.opt_str("classpath").to_string(),
        custom_args: cfg.opt_str("customArgs").to_string(),
        color_output: cfg.opt_bool("colorOutput"),
        build: BuildOpts::of(cfg),
    }
}

// ---- detection (detectJavaApp.ts) ----

static APPLICATION_PLUGIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)(^|[\s(\[,;])application\b").expect("regex"));
static ORG_GRADLE_APPLICATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"org\.gradle\.application").expect("regex"));
static SPRING_BUILD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)spring-boot-starter|spring-boot-maven-plugin|org\.springframework\.boot").expect("regex"));
static QUARKUS_BUILD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)io\.quarkus|quarkus-maven-plugin").expect("regex"));
static TOMCAT_BUILD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)tomcat-embed-core|org\.apache\.tomcat").expect("regex"));

/// What the build files and the source tree of a folder say (`detectJavaApp` / `probeBuildTool`).
struct Probe {
    build_tool: Option<BuildTool>,
    has_application_plugin: bool,
    has_source_tree: bool,
    /// Another adapter (Spring Boot, Quarkus, Tomcat) owns the project.
    framework: bool,
}

impl Probe {
    fn read(fs: &Fs, dir: &str) -> Probe {
        let has_pom = fs.exists(&fs.child(dir, "pom.xml"));
        let has_kts = fs.exists(&fs.child(dir, "build.gradle.kts"));
        let has_gradle = has_kts || fs.exists(&fs.child(dir, "build.gradle"));
        let has_source_tree = fs.exists(&fs.child(dir, "src/main/java")) || fs.exists(&fs.child(dir, "src/main/kotlin"));
        let build_tool = if has_pom {
            Some(BuildTool::Maven)
        } else if has_gradle {
            Some(BuildTool::Gradle)
        } else {
            None
        };
        let file = if has_pom {
            "pom.xml"
        } else if has_kts {
            "build.gradle.kts"
        } else {
            "build.gradle"
        };
        let text = if build_tool.is_some() { fs.read_in(dir, file).unwrap_or_default() } else { String::new() };
        let has_application_plugin = build_tool == Some(BuildTool::Gradle) && (APPLICATION_PLUGIN.is_match(&text) || ORG_GRADLE_APPLICATION.is_match(&text));
        let framework = SPRING_BUILD.is_match(&text) || QUARKUS_BUILD.is_match(&text) || TOMCAT_BUILD.is_match(&text);
        Probe { build_tool, has_application_plugin, has_source_tree, framework }
    }

    /// A build file or a source tree: Java-ish enough to surface a configuration.
    fn is_java(&self) -> bool {
        self.build_tool.is_some() || self.has_source_tree
    }
}

fn tool_name(bt: Option<BuildTool>) -> &'static str {
    bt.map_or("maven", BuildTool::as_str)
}

fn tool_json(bt: Option<BuildTool>) -> Value {
    bt.map_or(Value::Null, |b| json!(b.as_str()))
}

/// The build root, the wrapper to use and the root as the form shows it.
struct Roots {
    build_root: String,
    gradle_command: &'static str,
}

fn roots(fs: &Fs, dir: &str, bt: Option<BuildTool>) -> Roots {
    let gradle_root = if bt == Some(BuildTool::Gradle) { fs::find_gradle_root(fs, dir) } else { dir.to_string() };
    let maven_root = if bt == Some(BuildTool::Maven) { fs::find_maven_root(fs, dir) } else { dir.to_string() };
    let build_root = if bt == Some(BuildTool::Gradle) { gradle_root.clone() } else { maven_root };
    // The wrapper of the build root (not the sub-module) wins.
    let gradle_command = if bt == Some(BuildTool::Gradle) && fs.exists(&fs.child(&gradle_root, "gradlew")) { WRAPPER } else { fs::detect_gradle_command(fs, dir) };
    Roots { build_root, gradle_command }
}

fn static_defaults(to: Value) -> Value {
    let mut t = json!({
        "customArgs": "", "jdkPath": "", "module": "", "gradlePath": "", "mavenPath": "", "debugPort": 5005, "colorOutput": true
    });
    for (k, v) in to.as_object().into_iter().flatten() {
        t[k] = v.clone();
    }
    json!({"type": "java", "typeOptions": t})
}

fn not_detected() -> Detection {
    Detection { defaults: json!({"type": "java", "typeOptions": {}}), context: json!({}), pending: vec![] }
}

impl Adapter for Java {
    fn kind(&self) -> &'static str {
        "java"
    }

    fn label(&self) -> &'static str {
        "Java Application"
    }

    /// `detect()` from the project's own files; installed JDKs and build tools stream in later. A
    /// Spring Boot / Quarkus / Tomcat project is not detected (their adapters own it); picking
    /// "Java Application" for it by hand is served by `detect_slow`, like `detectStreaming`.
    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        let probe = Probe::read(&fs, &dir);
        if !probe.is_java() {
            return not_detected();
        }
        if probe.framework {
            let mut pending = vec![GRADLE_COMMAND_FIELD, BUILD_ROOT_FIELD, MAIN_CLASS_FIELD];
            if probe.build_tool.is_some() {
                pending.push(CLASSPATH_FIELD);
            }
            pending.extend([JDK_FIELD, GRADLE_FIELD, MAVEN_FIELD]);
            return Detection { defaults: static_defaults(json!({})), context: json!({}), pending: pending.into_iter().map(String::from).collect() };
        }
        let bt = probe.build_tool;
        let main_list = main_classes::find_main_classes(&fs, &dir);
        let r = roots(&fs, &dir, bt);
        let launch_mode = bt.map_or("java-main", BuildTool::as_str);
        let classpath = bt.map(|b| fs::suggest_classpath(b, fs.platform));
        let defaults = static_defaults(json!({
            "launchMode": launch_mode,
            "buildTool": tool_name(bt),
            "gradleCommand": r.gradle_command,
            "mainClass": main_list.first().map_or("", |m| m.fqn.as_str()),
            "classpath": classpath.clone().unwrap_or_default(),
            "buildRoot": if r.build_root == dir { "" } else { r.build_root.as_str() },
        }));
        host::log(
            LogLevel::Info,
            &format!("Java detect: buildTool={}, launchMode={launch_mode}, mainClasses={}, buildRoot={}", bt.map_or("none", BuildTool::as_str), main_list.len(), r.build_root),
        );
        let mut context = json!({
            "buildTool": tool_json(bt),
            "gradleCommand": r.gradle_command,
            "hasApplicationPlugin": probe.has_application_plugin,
            "mainClasses": main_list.iter().map(main_classes::MainClass::to_json).collect::<Vec<_>>(),
            "jdks": [],
            "gradleInstalls": [],
            "mavenInstalls": [],
            "buildRoot": r.build_root,
        });
        if let Some(cp) = classpath {
            context["classpath"] = json!(cp);
        }
        Detection { defaults, context, pending: vec![JDK_FIELD.into(), GRADLE_FIELD.into(), MAVEN_FIELD.into()] }
    }

    /// `detectStreaming`: for a project `detect` left to the manual pick the build-tool verdict, wrapper,
    /// build root, main classes and classpath hint; then the JDKs and the Gradle / Maven installs.
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        let probe = Probe::read(&fs, &dir);
        if !probe.is_java() {
            host::log(LogLevel::Debug, "Java detectStreaming: no build file and no source tree - bailing");
            return;
        }
        if probe.framework {
            let bt = probe.build_tool;
            emit(StreamingPatch {
                context_patch: json!({"buildTool": tool_json(bt), "hasApplicationPlugin": probe.has_application_plugin}),
                defaults_patch: Some(json!({"type": "java", "typeOptions": {"buildTool": tool_name(bt), "launchMode": bt.map_or("java-main", BuildTool::as_str)}})),
                resolved: vec![],
            });
            let r = roots(&fs, &dir, bt);
            emit(StreamingPatch {
                context_patch: json!({"gradleCommand": r.gradle_command, "buildRoot": r.build_root}),
                defaults_patch: Some(json!({"typeOptions": {"gradleCommand": r.gradle_command, "buildRoot": if r.build_root == dir { "" } else { r.build_root.as_str() }}})),
                resolved: vec![GRADLE_COMMAND_FIELD.into(), BUILD_ROOT_FIELD.into()],
            });
            let mains = main_classes::find_main_classes(&fs, &dir);
            emit(StreamingPatch {
                context_patch: json!({"mainClasses": mains.iter().map(main_classes::MainClass::to_json).collect::<Vec<_>>()}),
                defaults_patch: mains.first().map(|m| json!({"typeOptions": {"mainClass": m.fqn}})),
                resolved: vec![MAIN_CLASS_FIELD.into()],
            });
            if let Some(b) = bt {
                let classpath = fs::suggest_classpath(b, fs.platform);
                emit(StreamingPatch {
                    context_patch: json!({"classpath": classpath}),
                    defaults_patch: Some(json!({"typeOptions": {"classpath": classpath}})),
                    resolved: vec![CLASSPATH_FIELD.into()],
                });
            }
        }
        stream_installs(project, JDK_FIELD, GRADLE_FIELD, MAVEN_FIELD, emit);
    }

    /// `JavaTypeOptionsSchema`: the enums, the debug port range and the `superRefine` rules.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let o = opts(cfg);
        let mut errors = Vec::new();
        let mut err = |k: &str, m: &str| errors.push(FieldError { field_key: format!("typeOptions.{k}"), message: m.to_string() });
        if !LAUNCH_MODES.contains(&o.launch_mode.as_str()) {
            err("launchMode", "Launch mode must be maven, gradle, java-main, maven-custom or gradle-custom");
        }
        if !["maven", "gradle"].contains(&o.build.build_tool.as_str()) {
            err("buildTool", "Build tool must be maven or gradle");
        }
        if ![WRAPPER, "gradle"].contains(&o.build.gradle_command.as_str()) {
            err("gradleCommand", "Gradle command must be ./gradlew or gradle");
        }
        if let Some(port) = cfg.opt("debugPort").filter(|v| !v.is_null()) {
            if !port.as_u64().is_some_and(|p| (1..=65535).contains(&p)) {
                err("debugPort", "Debug port must be a whole number between 1 and 65535");
            }
        }
        let mode = o.launch_mode.as_str();
        if matches!(mode, "maven" | "java-main") && o.main_class.trim().is_empty() {
            err("mainClass", &format!("mainClass is required for {mode} launch"));
        }
        if mode == "java-main" && o.classpath.trim().is_empty() {
            err("classpath", "classpath is required for java-main launch");
        }
        if matches!(mode, "maven-custom" | "gradle-custom") && o.custom_args.trim().is_empty() {
            err("customArgs", &format!("customArgs is required for {mode} launch"));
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

    /// `prepareLaunch({ debug: true })`: `MAVEN_OPTS` (exec:java runs in the Maven JVM), an init
    /// script for every `JavaExec` task (Gradle), or the `java` command line (java-main).
    fn debug_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        self.variant_launch(cfg, ctx, Variant::DEBUG)
    }

    /// `prepareLaunch({ debug, monitor })`: the agent and / or the JMX flags take the same way.
    fn variant_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx, v: Variant) -> Option<Result<LaunchSpec, String>> {
        Some(launch(cfg, ctx, &jvm_extras(v, debug_port(cfg, 5005))))
    }

    fn monitorable(&self, _cfg: &RunConfig) -> bool {
        true
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

/// The launch of `cfg`; `extra`: JVM options for the application JVM only (the JDWP agent, the JMX
/// flags of a monitored run).
fn launch(cfg: &RunConfig, ctx: &LaunchCtx, extra: &[String]) -> Result<LaunchSpec, String> {
    let o = opts(cfg);
    let b = &o.build;
    let mode = o.launch_mode.as_str();
    if !LAUNCH_MODES.contains(&mode) {
        return Err(format!("unknown launch mode \"{mode}\" (expected maven, gradle, java-main, maven-custom or gradle-custom)"));
    }
    let p = ctx.platform;
    let project_dir = p.join(&ctx.root, cfg.project_path());
    let has_build_root = !b.build_root.trim().is_empty();
    // `buildCwd`: only the maven and gradle modes run from the build root.
    let pre = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
    let cwd = if matches!(mode, "maven" | "gradle") && has_build_root { path_word(&b.build_root, &pre) } else { Word::lit(&project_dir) };
    let vars = VarCtx { cwd: literal(&cwd).unwrap_or_else(|| project_dir.clone()), ..pre };

    let (mut env, path_prepend) = java_env(&b.jdk_path, &vars);
    if o.color_output {
        for k in ["FORCE_COLOR", "CLICOLOR_FORCE"] {
            env.push((k.to_string(), Word::lit("1")));
        }
    }

    let mut files = Vec::new();
    if !extra.is_empty() && matches!(mode, "maven" | "maven-custom") {
        // No fork: the Maven JVM is the application's (JAVA_TOOL_OPTIONS would also reach JVMs it forks).
        env.push(("MAVEN_OPTS".to_string(), Word(vec![Seg::Env("MAVEN_OPTS".into()), Seg::Lit(format!(" {}", extra.join(" ")))])));
    }
    let mut init_script: Vec<Word> = Vec::new();
    if !extra.is_empty() && matches!(mode, "gradle" | "gradle-custom") {
        // Every JavaExec task's JVM (`application`'s run and custom ones); the daemon stays plain.
        let script = side_file(ctx, ".debug.gradle")?;
        files.push((script.clone(), gradle_agent_init_script("it instanceof JavaExec", extra)));
        init_script = vec![Word::lit("--init-script"), Word::lit(&script)];
    }
    let program_args = args_of(cfg.program_args(), &vars);
    let (program, mut args) = match mode {
        "maven" => {
            let mut args = vec![Word::lit("exec:java"), prefixed("-Dexec.mainClass=", resolve(&o.main_class, &vars))];
            if !program_args.is_empty() {
                args.push(prefixed("-Dexec.args=", joined(program_args, " ")));
            }
            (maven_program(&b.maven_path, &vars), args)
        }
        "gradle" => {
            // Multi-module: scope `run` to the chosen module (`:api:run`).
            let prefix = if has_build_root { literal(&cwd).map(|r| fs::gradle_module_prefix(&r, &project_dir)).unwrap_or_default() } else { String::new() };
            let task = if prefix.is_empty() { "run".to_string() } else { format!("{prefix}:run") };
            let mut args = vec![Word::lit("--console=plain"), Word::lit(&task)];
            if !program_args.is_empty() {
                args.push(prefixed("--args=", joined(program_args, " ")));
            }
            // VM args are not passed: the `run` task reads them from `applicationDefaultJvmArgs`.
            (gradle_program(&b.gradle_command, &b.gradle_path, &vars), args)
        }
        "maven-custom" => (maven_program(&b.maven_path, &vars), args_of(&o.custom_args, &vars)),
        "gradle-custom" => (gradle_program(&b.gradle_command, &b.gradle_path, &vars), args_of(&o.custom_args, &vars)),
        _ => {
            let mut args: Vec<Word> = extra.iter().map(|a| Word::lit(a)).collect();
            args.extend(args_of(cfg.vm_args(), &vars));
            let cp = o.classpath.trim();
            if !cp.is_empty() {
                // One argument of the script however long it is: it never reaches the IDE.
                args.push(Word::lit("-cp"));
                args.push(resolve(cp, &vars));
            }
            args.push(resolve(&o.main_class, &vars));
            args.extend(program_args);
            (java_program(&b.jdk_path, &vars), args)
        }
    };
    if !init_script.is_empty() {
        args.splice(0..0, init_script);
    }
    Ok(LaunchSpec { cwd, env, path_prepend, program, args, files, on_exit: None })
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "recomputeClasspath" | "validateProjectPath") {
            return None;
        }
        let Some(project) = session.project() else { return Some(not_open_reply()) };
        Some(match cmd {
            "recomputeClasspath" => recompute_classpath_reply(&project, msg, "java"),
            _ => validate_project_path_reply(&project, msg),
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_detect;
