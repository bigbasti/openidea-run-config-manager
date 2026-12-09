//! Spring Boot: `mvn spring-boot:run`, `gradle bootRun` or `java -cp … MainClass`.
//! Port of `src/adapters/spring-boot/SpringBootAdapter.ts` (detect, detectStreaming, buildCommand,
//! prepareLaunch without debug / monitoring), the `buildCwd` and rebuild watcher of
//! `ExecutionService.ts`, and the Spring Boot messages of `EditorPanel.ts` (`recomputeClasspath`,
//! `detectPort`, `validateProjectPath`).

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::probe;
use crate::util::platform::Platform;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, split_args, VarCtx};

pub mod build_path;
pub mod build_tools;
pub mod classpath;
pub mod detect;
pub mod jdks;
pub mod main_classes;
pub mod profiles;

use detect::{BuildTool, Fs};

pub struct SpringBoot;

/// `COLORED_LOG_PATTERN` of `SpringBootAdapter.ts`: no-break spaces, since the JVM splits
/// `JAVA_TOOL_OPTIONS` at ASCII whitespace.
pub(crate) const COLORED_LOG_PATTERN: &str = "%clr(%d{yyyy-MM-dd\\'T\\'HH:mm:ss.SSS}){faint}\u{a0}%clr(%5p)\u{a0}%clr([%t]){faint}\u{a0}%clr(%-40.40logger{39}){cyan}\u{a0}%clr(:){faint}\u{a0}%clr(%replace(%m){'(/[a-zA-Z0-9/._-]+)','\u{1b}[94m$1\u{1b}[0m'})\u{a0}%n%wEx";

const LAUNCH_MODES: [&str; 3] = ["maven", "gradle", "java-main"];
const WRAPPER: &str = "./gradlew";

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

// ---- words ----

/// Adjacent literals merged, empty ones dropped (so `Word::lit` comparisons hold).
fn norm(segs: Vec<Seg>) -> Word {
    let mut out: Vec<Seg> = Vec::new();
    for s in segs {
        match (s, out.last_mut()) {
            (Seg::Lit(l), _) if l.is_empty() => {}
            (Seg::Lit(l), Some(Seg::Lit(prev))) => prev.push_str(&l),
            (s, _) => out.push(s),
        }
    }
    Word(out)
}

fn prefixed(prefix: &str, w: Word) -> Word {
    let mut segs = vec![Seg::Lit(prefix.to_string())];
    segs.extend(w.0);
    norm(segs)
}

fn joined(words: Vec<Word>, sep: &str) -> Word {
    let mut segs = Vec::new();
    for (i, w) in words.into_iter().enumerate() {
        if i > 0 {
            segs.push(Seg::Lit(sep.to_string()));
        }
        segs.extend(w.0);
    }
    norm(segs)
}

/// An install path: a leading `~` is the user's home, `${...}` resolve.
pub(crate) fn path_word(raw: &str, vars: &VarCtx) -> Word {
    let raw = raw.trim();
    match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            let mut segs = vec![Seg::Env(vars.platform.home_var().to_string())];
            segs.extend(resolve(rest, vars).0);
            norm(segs)
        }
        _ => resolve(raw, vars),
    }
}

/// `<base>/<rel>` with the platform separator; trailing separators of `base` are dropped
/// (`replace(/[/\\]$/, '')` of the TS code).
fn sub_path(base: &Word, rel: &str, p: Platform) -> Word {
    let sep = if p.is_windows() { '\\' } else { '/' };
    let rel: String = rel.chars().map(|c| if c == '/' { sep } else { c }).collect();
    let mut segs = base.0.clone();
    match segs.last_mut() {
        Some(Seg::Lit(l)) => {
            let keep = l.trim_end_matches(['/', '\\']).len();
            l.truncate(keep);
            l.push(sep);
            l.push_str(&rel);
        }
        _ => segs.push(Seg::Lit(format!("{sep}{rel}"))),
    }
    norm(segs)
}

/// `mavenBinary`: `<mavenPath>/bin/mvn` (Windows `mvn.cmd`), else `mvn` from `PATH`.
pub(crate) fn maven_program(o: &Opts, vars: &VarCtx) -> Word {
    let p = vars.platform;
    if o.maven_path.trim().is_empty() {
        Word::lit(&p.tool("mvn"))
    } else {
        sub_path(&path_word(&o.maven_path, vars), &format!("bin/{}", p.tool("mvn")), p)
    }
}

/// `gradleBinary`: the wrapper of the working directory, `<gradlePath>/bin/gradle`, else `gradle`.
pub(crate) fn gradle_program(o: &Opts, vars: &VarCtx) -> Word {
    let p = vars.platform;
    if o.gradle_command == WRAPPER {
        // PowerShell runs a program of the current directory only with an explicit `.\`.
        Word::lit(&if p.is_windows() { format!(".\\{}", p.tool("gradlew")) } else { WRAPPER.to_string() })
    } else if o.gradle_path.trim().is_empty() {
        Word::lit(&p.tool("gradle"))
    } else {
        sub_path(&path_word(&o.gradle_path, vars), &format!("bin/{}", p.tool("gradle")), p)
    }
}

/// The JDK of the configuration: `JAVA_HOME` and `<jdk>/bin` first on `PATH` (nothing when blank).
pub(crate) fn java_env(o: &Opts, vars: &VarCtx) -> (Vec<(String, Word)>, Vec<Word>) {
    if o.jdk_path.trim().is_empty() {
        return (vec![], vec![]);
    }
    let home = path_word(&o.jdk_path, vars);
    let bin = sub_path(&home, "bin", vars.platform);
    (vec![("JAVA_HOME".to_string(), home)], vec![bin])
}

fn args_of(raw: &str, vars: &VarCtx) -> Vec<Word> {
    split_args(raw).iter().map(|a| resolve(a, vars)).collect()
}

fn literal(w: &Word) -> Option<String> {
    w.0.iter()
        .map(|s| match s {
            Seg::Lit(l) => Some(l.as_str()),
            Seg::Env(_) => None,
        })
        .collect()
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
        let env = probe::env(project);
        let found = jdks::detect_jdks(project, &env);
        emit(StreamingPatch {
            context_patch: json!({"jdks": found.iter().map(jdks::JdkInfo::path_only).collect::<Vec<_>>()}),
            defaults_patch: found.first().map(|j| json!({"typeOptions": {"jdkPath": j.path}})),
            resolved: vec![],
        });
        if found.is_empty() {
            emit(StreamingPatch { context_patch: json!({}), defaults_patch: None, resolved: vec![JDK_FIELD.into()] });
        } else {
            let enriched: Vec<Value> = jdks::probe_versions(project, &found).iter().map(jdks::JdkInfo::to_json).collect();
            emit(StreamingPatch { context_patch: json!({"jdks": enriched}), defaults_patch: None, resolved: vec![JDK_FIELD.into()] });
        }
        let bt = build_tools::detect_build_tools(project, &env);
        let first = |v: &[String]| v.first().cloned().unwrap_or_default();
        emit(StreamingPatch {
            context_patch: json!({"gradleInstalls": bt.gradle_installs, "mavenInstalls": bt.maven_installs}),
            defaults_patch: Some(json!({"typeOptions": {"gradlePath": first(&bt.gradle_installs), "mavenPath": first(&bt.maven_installs)}})),
            resolved: vec![GRADLE_FIELD.into(), MAVEN_FIELD.into()],
        });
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

        let (mut env, path_prepend) = java_env(&o, &vars);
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
                if !vm.is_empty() {
                    args.push(prefixed("-Dspring-boot.run.jvmArguments=", resolve(vm, &vars)));
                }
                (maven_program(&o, &vars), args)
            }
            "gradle" => {
                // Multi-module: scope bootRun to the chosen module (`:api:bootRun`).
                let prefix = if has_build_root { literal(&cwd).map(|r| detect::gradle_module_prefix(&r, &project_dir)).unwrap_or_default() } else { String::new() };
                let task = if prefix.is_empty() { "bootRun".to_string() } else { format!("{prefix}:bootRun") };
                let mut args = vec![Word::lit(&task)];
                let mut run_args = Vec::new();
                if !profiles.is_empty() {
                    run_args.push(prefixed("--spring.profiles.active=", resolve(profiles, &vars)));
                }
                run_args.extend(program_args);
                if !run_args.is_empty() {
                    args.push(prefixed("--args=", joined(run_args, " ")));
                }
                (gradle_program(&o, &vars), args)
            }
            _ => {
                let java = if o.jdk_path.trim().is_empty() {
                    Word::lit(&p.tool("java"))
                } else {
                    sub_path(&path_word(&o.jdk_path, &vars), &format!("bin/{}", p.tool("java")), p)
                };
                let mut args = args_of(cfg.vm_args(), &vars);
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
        Ok(LaunchSpec { cwd, env, path_prepend, program, args, files: vec![], on_exit: None })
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
        let cwd = if o.build_root.trim().is_empty() { Word::lit(&project_dir) } else { path_word(&o.build_root, &vars) };
        let prefix = literal(&cwd).map(|r| detect::gradle_module_prefix(&r, &project_dir)).unwrap_or_default();
        let task = |t: &str| Word::lit(&if prefix.is_empty() { t.to_string() } else { format!("{prefix}:{t}") });
        let (env, path_prepend) = java_env(&o, &vars);
        Some(LaunchSpec {
            cwd,
            env,
            path_prepend,
            program: gradle_program(&o, &vars),
            args: vec![Word::lit("-t"), Word::lit("--console=plain"), task("classes"), task("processResources")],
            files: vec![],
            on_exit: None,
        })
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

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

fn error(message: String) -> Value {
    json!({"cmd": "error", "message": message})
}

/// The form's values as a configuration (a cleared name or id does not stop the recompute).
fn config_of(msg: &Value) -> Result<RunConfig, String> {
    let mut v = msg.get("config").cloned().filter(Value::is_object).ok_or("no configuration in the message")?;
    for (k, fallback) in [("id", "editor"), ("name", "configuration"), ("type", "spring-boot")] {
        if v.get(k).and_then(Value::as_str).is_none_or(str::is_empty) {
            v[k] = json!(fallback);
        }
    }
    if !v.get("typeOptions").is_some_and(Value::is_object) {
        v["typeOptions"] = json!({});
    }
    RunConfig::from_value(v)
}

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "recomputeClasspath" | "detectPort" | "validateProjectPath") {
            return None;
        }
        let Some(project) = session.project() else {
            return Some(vec![error("The project of this configuration is not open.".into())]);
        };
        Some(match cmd {
            "recomputeClasspath" => {
                let reply = config_of(msg).map_err(classpath::RecomputeError::Failed).and_then(|cfg| classpath::recompute_classpath(&project, &cfg, "editor"));
                match reply {
                    Ok(cp) => vec![json!({"cmd": "classpathComputed", "classpath": cp})],
                    Err(classpath::RecomputeError::TimedOut { stderr, .. }) => {
                        // `EditorPanel.ts`: a toast with the hint, the form banner, the stderr tail in the log.
                        host::notify(
                            openidea_plugin::NotificationLevel::Warning,
                            "Run Configurations",
                            "Recompute timed out. This is almost always the Gradle/Maven daemon warming up on first run — click \"Recompute classpath\" again; the retry normally finishes in a few seconds.",
                        );
                        let mut from = stderr.len().saturating_sub(2000);
                        while !stderr.is_char_boundary(from) {
                            from += 1;
                        }
                        host::log(LogLevel::Warn, &format!("recomputeClasspath timed out after 90s. Stderr tail:\n{}", &stderr[from..]));
                        let more = if stderr.trim().is_empty() { "" } else { " See the plugin log for the build tool's last output." };
                        vec![error(format!("Classpath recompute timed out — click Recompute again.{more}"))]
                    }
                    Err(e) => {
                        host::log(LogLevel::Warn, &format!("recomputeClasspath: {e}"));
                        vec![error(format!("Classpath recompute failed: {e}"))]
                    }
                }
            }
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
            _ => {
                let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("");
                let fs = Fs::new(&project);
                vec![build_path::validate_build_project_path(&fs, s("projectPath"), s("buildTool")).reply(s("fieldKey"))]
            }
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_detect;
