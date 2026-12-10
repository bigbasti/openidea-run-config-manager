//! Tomcat: deploys a WAR or an exploded web app into a per-configuration `CATALINA_BASE` and runs
//! `catalina.sh run` / `catalina.bat run`.
//! Port of `src/adapters/tomcat/TomcatAdapter.ts` (detect, detectStreaming, buildCommand),
//! `detectTomcat.ts` and `tomcatRuntime.ts` (`prepareTomcatLaunch`), plus the rebuild watcher of
//! `ExecutionService.ts` that the form's "Rebuild on save" describes.
//!
//! The work `prepareTomcatLaunch` does before Tomcat starts (build, artifact re-selection,
//! `CATALINA_BASE` scaffold, deployment) runs in a helper script at the start of the run
//! ([`runtime`]); `CATALINA_BASE` is `<plugin_dir>/tomcat-<fnv(root)>-<ide id>` instead of
//! `.vscode/rcm-tomcat/<id>`, so the project stays clean.
//!
//! Debugging puts the JDWP agent (`debugPort`, default 8000) into `CATALINA_OPTS` of the debug
//! branches of the launch script, so only Tomcat's JVM gets it (not the build before it).
//! Monitoring adds the JMX flags there too (or uses the configuration's own `jmxPort`).
//! Not ported: the 10-minute build timeout
//! (the run can be stopped) and the download buttons.

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::adapters::java_shared::fs::{find_gradle_root, Fs};
use crate::adapters::java_shared::{gradle_program, gradle_watch, java_env, joined, maven_program, not_open_reply, path_word, prefixed, stream_installs, validate_project_path_reply, WRAPPER};
use crate::adapters::spring_boot::detect::{has_custom_logback, has_spring_boot_devtools};
use crate::adapters::spring_boot::profiles::find_spring_profiles;
use crate::adapters::spring_boot::COLORED_LOG_PATTERN;
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{debug_port, jdwp_agent, jmx_flags, DebugKind, LaunchCtx, LaunchSpec, Variant};
use crate::model::RunConfig;
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::Platform;
use crate::util::shell::Word;
use crate::vars::{resolve, VarCtx};

pub mod detect;
pub mod runtime;

pub struct Tomcat;

const TOMCAT_FIELD: &str = "typeOptions.tomcatHome";
const JDK_FIELD: &str = "typeOptions.jdkPath";
const GRADLE_FIELD: &str = "typeOptions.gradlePath";
const MAVEN_FIELD: &str = "typeOptions.mavenPath";
const ARTIFACT_FIELD: &str = "typeOptions.artifactPath";
const ARTIFACT_KIND_FIELD: &str = "typeOptions.artifactKind";

const BUILD_TOOLS: [&str; 3] = ["gradle", "maven", "none"];
const ARTIFACT_KINDS: [&str; 2] = ["war", "exploded"];

/// `TomcatTypeOptions`, with the defaults the editor seeds (`EditorPanel.ts`).
struct Opts {
    tomcat_home: String,
    jdk_path: String,
    http_port: u32,
    https_port: Option<u32>,
    ajp_port: Option<u32>,
    jmx_port: Option<u32>,
    build_project_path: String,
    build_root: String,
    build_tool: String,
    gradle_command: String,
    gradle_path: String,
    maven_path: String,
    artifact_path: String,
    artifact_kind: String,
    application_context: String,
    profiles: String,
    vm_options: String,
    reloadable: bool,
    rebuild_on_save: bool,
    color_output: bool,
}

fn opts(cfg: &RunConfig) -> Opts {
    let s = |k: &str| cfg.opt(k).and_then(Value::as_str).map(str::to_string);
    let port = |k: &str| cfg.opt_u32(k).filter(|p| *p > 0);
    Opts {
        tomcat_home: cfg.opt_str("tomcatHome").to_string(),
        jdk_path: cfg.opt_str("jdkPath").to_string(),
        http_port: port("httpPort").unwrap_or(8080),
        https_port: port("httpsPort"),
        ajp_port: port("ajpPort"),
        jmx_port: port("jmxPort"),
        build_project_path: cfg.opt_str("buildProjectPath").to_string(),
        build_root: cfg.opt_str("buildRoot").to_string(),
        build_tool: s("buildTool").unwrap_or_else(|| "gradle".into()),
        gradle_command: s("gradleCommand").unwrap_or_else(|| WRAPPER.into()),
        gradle_path: cfg.opt_str("gradlePath").to_string(),
        maven_path: cfg.opt_str("mavenPath").to_string(),
        artifact_path: cfg.opt_str("artifactPath").to_string(),
        artifact_kind: s("artifactKind").unwrap_or_else(|| "war".into()),
        application_context: s("applicationContext").unwrap_or_else(|| "/".into()),
        profiles: cfg.opt_str("profiles").to_string(),
        vm_options: cfg.opt_str("vmOptions").to_string(),
        reloadable: cfg.opt("reloadable").and_then(Value::as_bool).unwrap_or(true),
        rebuild_on_save: cfg.opt_bool("rebuildOnSave"),
        color_output: cfg.opt_bool("colorOutput"),
    }
}

/// `resolveBuildProjectUri`: `buildProjectPath || projectPath` under the workspace folder.
fn build_project_dir(cfg: &RunConfig, o: &Opts, root: &str, p: Platform) -> String {
    let rel = if o.build_project_path.trim().is_empty() { cfg.project_path() } else { o.build_project_path.trim() };
    p.join(root, rel)
}

/// `<plugin_dir>/tomcat-<fnv(root)>-<ide id>`: the configuration's `CATALINA_BASE`.
pub fn catalina_base(plugin_dir: &str, ctx: &LaunchCtx) -> String {
    let sep = if plugin_dir.contains('\\') { '\\' } else { '/' };
    format!("{plugin_dir}{sep}tomcat-{}-{}", fnv1a64_hex(&ctx.root), ctx.ide_id)
}

/// `<plugin_dir>/launch-<fnv(root)>-<ide id>_tomcat.<sh|ps1>`: the helper that prepares and starts Tomcat.
pub fn helper_path(plugin_dir: &str, ctx: &LaunchCtx) -> String {
    let sep = if plugin_dir.contains('\\') { '\\' } else { '/' };
    format!("{plugin_dir}{sep}launch-{}-{}_tomcat.{}", fnv1a64_hex(&ctx.root), ctx.ide_id, ctx.platform.script_ext())
}

/// A path under `CATALINA_BASE`, with the separator of the plugin directory.
fn base_child(base: &str, rel: &str) -> String {
    let sep = if base.contains('\\') { "\\" } else { "/" };
    format!("{base}{sep}{}", rel.replace('/', sep))
}

/// `buildCommand` + `prepareTomcatLaunch` with the plugin directory given (tests use a real one).
pub fn launch_in(cfg: &RunConfig, ctx: &LaunchCtx, plugin_dir: &str) -> Result<LaunchSpec, String> {
    let o = opts(cfg);
    let p = ctx.platform;
    if o.tomcat_home.trim().is_empty() {
        return Err("no Tomcat installation (tomcatHome) is configured".to_string());
    }
    if o.artifact_path.trim().is_empty() {
        return Err("no artifact to deploy (artifactPath) is configured".to_string());
    }
    if !BUILD_TOOLS.contains(&o.build_tool.as_str()) {
        return Err(format!("unknown build tool \"{}\" (expected gradle, maven or none)", o.build_tool));
    }
    if !ARTIFACT_KINDS.contains(&o.artifact_kind.as_str()) {
        return Err(format!("unknown artifact kind \"{}\" (expected war or exploded)", o.artifact_kind));
    }
    let deploy_name = runtime::deploy_name(&o.application_context)?;
    let project_dir = build_project_dir(cfg, &o, &ctx.root, p);
    let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
    let base = catalina_base(plugin_dir, ctx);
    let home = path_word(&o.tomcat_home, &vars);

    // Environment: CATALINA_BASE / CATALINA_HOME, the JDK, CATALINA_OPTS, colors.
    let (jdk_env, path_prepend) = java_env(&o.jdk_path, &vars);
    let mut env = vec![("CATALINA_BASE".to_string(), Word::lit(&base)), ("CATALINA_HOME".to_string(), home)];
    env.extend(jdk_env);
    let mut catalina_opts: Vec<Word> = Vec::new();
    if !o.vm_options.trim().is_empty() {
        catalina_opts.push(resolve(o.vm_options.trim(), &vars));
    }
    if !o.profiles.trim().is_empty() {
        catalina_opts.push(prefixed("-Dspring.profiles.active=", resolve(o.profiles.trim(), &vars)));
    }
    if let Some(port) = o.jmx_port {
        for flag in [
            "-Dcom.sun.management.jmxremote".to_string(),
            format!("-Dcom.sun.management.jmxremote.port={port}"),
            "-Dcom.sun.management.jmxremote.ssl=false".to_string(),
            "-Dcom.sun.management.jmxremote.authenticate=false".to_string(),
        ] {
            catalina_opts.push(Word::lit(&flag));
        }
    }
    if o.color_output {
        catalina_opts.push(Word::lit("-Dspring.output.ansi.enabled=ALWAYS"));
        for (k, v) in [("FORCE_COLOR", "1"), ("CLICOLOR_FORCE", "1"), ("SPRING_OUTPUT_ANSI_ENABLED", "ALWAYS")] {
            env.push((k.to_string(), Word::lit(v)));
        }
        env.push(("JAVA_TOOL_OPTIONS".to_string(), Word::lit(&format!("-Dspring.output.ansi.enabled=ALWAYS -Dlogging.pattern.console={COLORED_LOG_PATTERN}"))));
    }
    if !catalina_opts.is_empty() {
        env.push(("CATALINA_OPTS".to_string(), joined(catalina_opts, " ")));
    }

    // The steps before `catalina run`.
    let build = match o.build_tool.as_str() {
        "gradle" => runtime::Build::Gradle {
            program: gradle_program(&o.gradle_command, &o.gradle_path, &vars),
            root: (!o.build_root.trim().is_empty()).then(|| path_word(&o.build_root, &vars)),
            walk_up: o.gradle_command == WRAPPER,
        },
        "maven" => runtime::Build::Maven { program: maven_program(&o.maven_path, &vars) },
        _ => runtime::Build::None,
    };
    let plan = runtime::Plan {
        name: cfg.name().to_string(),
        project_dir: Word::lit(&project_dir),
        build,
        artifact: path_word(&o.artifact_path, &vars),
        kind: if o.artifact_kind == "exploded" { "exploded" } else { "war" },
        deploy_name,
        reloadable: o.reloadable,
    };
    let helper = helper_path(plugin_dir, ctx);
    let files = vec![
        (base_child(&base, "conf/server.xml"), runtime::server_xml(o.http_port, o.https_port, o.ajp_port)),
        (helper.clone(), plan.helper(p)),
    ];
    // Unix: `sh <helper>` (exec'd); Windows: the helper runs in the launch script's PowerShell.
    let (program, args) = if p.is_windows() { (Word::lit(&helper), vec![]) } else { (Word::lit("sh"), vec![Word::lit(&helper)]) };
    Ok(LaunchSpec { cwd: Word::lit(&base), env, path_prepend, program, args, files, on_exit: None })
}

/// `spec` with `agent` added to `CATALINA_OPTS` (catalina puts it on Tomcat's `java` line only).
pub fn with_agent(mut spec: LaunchSpec, agent: &str) -> LaunchSpec {
    match spec.env.iter_mut().find(|(k, _)| k == "CATALINA_OPTS") {
        Some((_, opts)) => *opts = joined(vec![opts.clone(), Word::lit(agent)], " "),
        None => spec.env.push(("CATALINA_OPTS".to_string(), Word::lit(agent))),
    }
    spec
}

/// `watch_launch` with the plugin directory given. The watcher runs in the folder the build runs
/// in: the build root when set, the project with system Gradle, else (wrapper) the Gradle root the
/// build's helper finds by walking up, found the same way by a watcher helper script.
pub fn watch_in(cfg: &RunConfig, ctx: &LaunchCtx, plugin_dir: &str) -> Option<LaunchSpec> {
    let o = opts(cfg);
    if !o.rebuild_on_save || o.build_tool != "gradle" {
        return None;
    }
    let p = ctx.platform;
    let project_dir = build_project_dir(cfg, &o, &ctx.root, p);
    let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
    if !o.build_root.trim().is_empty() || o.gradle_command != WRAPPER {
        return Some(gradle_watch(&o.gradle_command, &o.gradle_path, &o.jdk_path, &o.build_root, &project_dir, &vars));
    }
    let helper = helper_path(plugin_dir, ctx).replace("_tomcat.", "_tomcat-watch.");
    let text = runtime::watch_helper(&Word::lit(&project_dir), &gradle_program(&o.gradle_command, &o.gradle_path, &vars), p);
    let (env, path_prepend) = java_env(&o.jdk_path, &vars);
    let (program, args) = if p.is_windows() { (Word::lit(&helper), vec![]) } else { (Word::lit("sh"), vec![Word::lit(&helper)]) };
    Some(LaunchSpec { cwd: Word::lit(&project_dir), env, path_prepend, program, args, files: vec![(helper, text)], on_exit: None })
}

impl Adapter for Tomcat {
    fn kind(&self) -> &'static str {
        "tomcat"
    }

    fn label(&self) -> &'static str {
        "Tomcat"
    }

    /// `detect()` from the project's own files. Tomcat is user-declared: every folder qualifies.
    /// The installs, JDKs, build tools and artifacts stream in ([`Adapter::detect_slow`]).
    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        let gradle_root = find_gradle_root(&fs, &dir);
        let profiles = find_spring_profiles(&fs, &dir);
        let has_dev_tools = has_spring_boot_devtools(&fs, &dir);
        let has_custom_logback = has_custom_logback(&fs, &dir);
        host::log(LogLevel::Info, &format!("Tomcat detect: buildRoot={gradle_root}, profiles={}", profiles.len()));
        let defaults = json!({
            "type": "tomcat",
            "typeOptions": {
                "tomcatHome": "",
                "jdkPath": "",
                "httpPort": 8080,
                "buildProjectPath": "",
                // Only when walking up moved: single-module projects keep run.json tidy.
                "buildRoot": if gradle_root == dir { "" } else { gradle_root.as_str() },
                "buildTool": "gradle",
                "gradleCommand": WRAPPER,
                "gradlePath": "",
                "mavenPath": "",
                "artifactPath": "",
                "artifactKind": "war",
                "applicationContext": "/",
                "profiles": "",
                "vmOptions": "",
                "reloadable": true,
                "rebuildOnSave": false,
            }
        });
        let context = json!({
            "tomcatInstalls": [],
            "jdks": [],
            "gradleInstalls": [],
            "mavenInstalls": [],
            "artifacts": [],
            "buildRoot": gradle_root,
            "profiles": profiles,
            "hasDevTools": has_dev_tools,
            "hasCustomLogback": has_custom_logback,
        });
        let pending = [ARTIFACT_FIELD, ARTIFACT_KIND_FIELD, TOMCAT_FIELD, JDK_FIELD, GRADLE_FIELD, MAVEN_FIELD].map(String::from).to_vec();
        Detection { defaults, context, pending }
    }

    /// The probes of `detectStreaming`: artifacts, Tomcat installs, JDKs (then their versions),
    /// Gradle / Maven installs.
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        let artifacts = detect::find_tomcat_artifacts(&fs, &fs.abs(folder));
        emit(StreamingPatch {
            context_patch: json!({"artifacts": artifacts.iter().map(detect::Artifact::to_json).collect::<Vec<_>>()}),
            defaults_patch: artifacts.first().map(|a| json!({"typeOptions": {"artifactPath": a.path, "artifactKind": a.kind}})),
            resolved: vec![ARTIFACT_FIELD.into(), ARTIFACT_KIND_FIELD.into()],
        });
        let env = crate::probe::env(project);
        let installs = detect::detect_tomcat_installs(project, &env, fs.platform);
        host::log(LogLevel::Info, &format!("Tomcat detect: tomcatInstalls={}, artifacts={}", installs.len(), artifacts.len()));
        emit(StreamingPatch {
            defaults_patch: installs.first().map(|h| json!({"typeOptions": {"tomcatHome": h}})),
            context_patch: json!({"tomcatInstalls": installs}),
            resolved: vec![TOMCAT_FIELD.into()],
        });
        stream_installs(project, JDK_FIELD, GRADLE_FIELD, MAVEN_FIELD, emit);
    }

    /// `TomcatTypeOptionsSchema`: the enums, the port ranges and the `superRefine` rules.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let o = opts(cfg);
        let mut errors = Vec::new();
        let mut err = |k: &str, m: &str| errors.push(FieldError { field_key: format!("typeOptions.{k}"), message: m.to_string() });
        if o.tomcat_home.trim().is_empty() {
            err("tomcatHome", "tomcatHome is required");
        }
        if o.artifact_path.trim().is_empty() {
            err("artifactPath", "artifactPath is required — pick a WAR or exploded directory");
        }
        if !BUILD_TOOLS.contains(&o.build_tool.as_str()) {
            err("buildTool", "Build tool must be gradle, maven or none");
        }
        if ![WRAPPER, "gradle"].contains(&o.gradle_command.as_str()) {
            err("gradleCommand", "Gradle command must be ./gradlew or gradle");
        }
        if !ARTIFACT_KINDS.contains(&o.artifact_kind.as_str()) {
            err("artifactKind", "Artifact kind must be war or exploded");
        }
        for (k, label, required) in [("httpPort", "HTTP port", true), ("httpsPort", "HTTPS port", false), ("ajpPort", "AJP port", false), ("jmxPort", "JMX port", false), ("debugPort", "Debug port", false)] {
            match cfg.opt(k).filter(|v| !v.is_null()) {
                Some(v) if !v.as_u64().is_some_and(|p| (1..=65535).contains(&p)) => err(k, &format!("{label} must be a whole number between 1 and 65535")),
                None if required => err(k, &format!("{label} is required")),
                _ => {}
            }
        }
        if let Err(e) = runtime::deploy_name(&o.application_context) {
            err("applicationContext", &format!("Application context: {e}"));
        }
        errors
    }

    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let dir = host::fs::plugin_dir().map_err(|e| format!("plugin directory: {e}"))?;
        launch_in(cfg, ctx, &dir)
    }

    fn debugger(&self, cfg: &RunConfig) -> Option<DebugKind> {
        Some(DebugKind::Jvm { port: debug_port(cfg, 8000) })
    }

    fn debug_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        self.variant_launch(cfg, ctx, Variant::DEBUG)
    }

    /// The agent and / or the JMX flags join `CATALINA_OPTS`. A configuration with its own
    /// `jmxPort` is monitored on that port ([`Adapter::own_jmx_port`]) and gets no second set.
    fn variant_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx, v: Variant) -> Option<Result<LaunchSpec, String>> {
        let own = self.own_jmx_port(cfg);
        Some(self.launch(cfg, ctx).map(|mut spec| {
            if v.debug {
                spec = with_agent(spec, &jdwp_agent(debug_port(cfg, 8000)));
            }
            if let Some(port) = v.jmx_port.filter(|p| Some(*p) != own) {
                spec = with_agent(spec, &jmx_flags(port).join(" "));
            }
            spec
        }))
    }

    fn monitorable(&self, _cfg: &RunConfig) -> bool {
        true
    }

    fn own_jmx_port(&self, cfg: &RunConfig) -> Option<u16> {
        opts(cfg).jmx_port.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0)
    }

    /// "Rebuild on save" (Gradle only): `gradle -t :<module>:classes :<module>:processResources` in
    /// the build root, as for Spring Boot.
    fn watch_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<LaunchSpec> {
        let dir = host::fs::plugin_dir().ok()?;
        watch_in(cfg, ctx, &dir)
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

impl EditorActions for Actions {
    /// The "Build project path" field validates its folder (`validateBuildPath: 'either'`).
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if cmd != "validateProjectPath" {
            return None;
        }
        Some(match session.project() {
            Some(project) => validate_project_path_reply(&project, msg),
            None => not_open_reply(),
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_detect;
