//! What the Spring Boot and Java adapters share: file access and build-root detection (`fs`), main
//! classes, JDKs, build tools, the build-path check, the classpath recompute, and the words of a
//! build-tool / JVM launch (`mvn`, `gradlew`, `java`, `JAVA_HOME`).

use openidea_plugin::{host, Project};
use serde_json::{json, Value};

use super::StreamingPatch;
use crate::model::RunConfig;
use crate::probe;
use crate::util::platform::Platform;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, split_args, VarCtx};

pub mod build_path;
pub mod build_tools;
pub mod classpath;
pub mod discover;
pub mod fs;
pub mod jdks;
pub mod main_classes;

pub const WRAPPER: &str = "./gradlew";

/// The type options every build-tool launch reads (Spring Boot and Java agree on their names).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOpts {
    pub build_tool: String,
    pub gradle_command: String,
    pub jdk_path: String,
    pub gradle_path: String,
    pub maven_path: String,
    pub build_root: String,
}

impl BuildOpts {
    /// `buildTool` defaults to the one the launch mode names (legacy entries have no `buildTool`).
    pub fn of(cfg: &RunConfig) -> BuildOpts {
        let s = |k: &str| cfg.opt(k).and_then(Value::as_str).map(str::to_string);
        let mode = s("launchMode").or_else(|| s("buildTool")).unwrap_or_else(|| "maven".into());
        BuildOpts {
            build_tool: s("buildTool").unwrap_or_else(|| if mode.starts_with("gradle") { "gradle".into() } else { "maven".into() }),
            gradle_command: s("gradleCommand").unwrap_or_else(|| WRAPPER.into()),
            jdk_path: cfg.opt_str("jdkPath").to_string(),
            gradle_path: cfg.opt_str("gradlePath").to_string(),
            maven_path: cfg.opt_str("mavenPath").to_string(),
            build_root: cfg.opt_str("buildRoot").to_string(),
        }
    }
}

// ---- words ----

/// Adjacent literals merged, empty ones dropped (so `Word::lit` comparisons hold).
pub fn norm(segs: Vec<Seg>) -> Word {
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

pub fn prefixed(prefix: &str, w: Word) -> Word {
    let mut segs = vec![Seg::Lit(prefix.to_string())];
    segs.extend(w.0);
    norm(segs)
}

pub fn joined(words: Vec<Word>, sep: &str) -> Word {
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
pub fn path_word(raw: &str, vars: &VarCtx) -> Word {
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
pub fn sub_path(base: &Word, rel: &str, p: Platform) -> Word {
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
pub fn maven_program(maven_path: &str, vars: &VarCtx) -> Word {
    let p = vars.platform;
    if maven_path.trim().is_empty() {
        Word::lit(&p.tool("mvn"))
    } else {
        sub_path(&path_word(maven_path, vars), &format!("bin/{}", p.tool("mvn")), p)
    }
}

/// `gradleBinary`: the wrapper of the working directory, `<gradlePath>/bin/gradle`, else `gradle`.
pub fn gradle_program(gradle_command: &str, gradle_path: &str, vars: &VarCtx) -> Word {
    let p = vars.platform;
    if gradle_command == WRAPPER {
        // PowerShell runs a program of the current directory only with an explicit `.\`.
        Word::lit(&if p.is_windows() { format!(".\\{}", p.tool("gradlew")) } else { WRAPPER.to_string() })
    } else if gradle_path.trim().is_empty() {
        Word::lit(&p.tool("gradle"))
    } else {
        sub_path(&path_word(gradle_path, vars), &format!("bin/{}", p.tool("gradle")), p)
    }
}

/// `<jdkPath>/bin/java` (Windows `java.exe`), else `java` from `PATH`.
pub fn java_program(jdk_path: &str, vars: &VarCtx) -> Word {
    let p = vars.platform;
    if jdk_path.trim().is_empty() {
        Word::lit(&p.tool("java"))
    } else {
        sub_path(&path_word(jdk_path, vars), &format!("bin/{}", p.tool("java")), p)
    }
}

/// The JDK of the configuration: `JAVA_HOME` and `<jdk>/bin` first on `PATH` (nothing when blank).
pub fn java_env(jdk_path: &str, vars: &VarCtx) -> (Vec<(String, Word)>, Vec<Word>) {
    if jdk_path.trim().is_empty() {
        return (vec![], vec![]);
    }
    let home = path_word(jdk_path, vars);
    let bin = sub_path(&home, "bin", vars.platform);
    (vec![("JAVA_HOME".to_string(), home)], vec![bin])
}

/// `startRebuildWatcher` of `ExecutionService.ts`: `gradle -t --console=plain :<module>:classes
/// :<module>:processResources` in the build root (the project folder when `build_root` is blank),
/// with the configuration's JDK. Spring Boot and Tomcat (`rebuildOnSave`) share it.
pub fn gradle_watch(gradle_command: &str, gradle_path: &str, jdk_path: &str, build_root: &str, project_dir: &str, vars: &VarCtx) -> crate::launch::LaunchSpec {
    let cwd = if build_root.trim().is_empty() { Word::lit(project_dir) } else { path_word(build_root, vars) };
    let prefix = literal(&cwd).map(|r| fs::gradle_module_prefix(&r, project_dir)).unwrap_or_default();
    let task = |t: &str| Word::lit(&if prefix.is_empty() { t.to_string() } else { format!("{prefix}:{t}") });
    let (env, path_prepend) = java_env(jdk_path, vars);
    crate::launch::LaunchSpec {
        cwd,
        env,
        path_prepend,
        program: gradle_program(gradle_command, gradle_path, vars),
        args: vec![Word::lit("-t"), Word::lit("--console=plain"), task("classes"), task("processResources")],
        files: vec![],
        on_exit: None,
    }
}

/// `split_args` with every argument's variables resolved.
pub fn args_of(raw: &str, vars: &VarCtx) -> Vec<Word> {
    split_args(raw).iter().map(|a| resolve(a, vars)).collect()
}

/// The text of a word without environment references.
pub fn literal(w: &Word) -> Option<String> {
    w.0.iter()
        .map(|s| match s {
            Seg::Lit(l) => Some(l.as_str()),
            Seg::Env(_) => None,
        })
        .collect()
}

// ---- detection streaming ----

/// The JDK probes: paths first, then their versions (the `resolved` field is the JDK dropdown).
fn stream_jdks(project: &Project, env: &[(String, String)], jdk_field: &str, emit: &mut dyn FnMut(StreamingPatch)) {
    let found = jdks::detect_jdks(project, env);
    emit(StreamingPatch {
        context_patch: json!({"jdks": found.iter().map(jdks::JdkInfo::path_only).collect::<Vec<_>>()}),
        defaults_patch: found.first().map(|j| json!({"typeOptions": {"jdkPath": j.path}})),
        resolved: vec![],
    });
    if found.is_empty() {
        emit(StreamingPatch { context_patch: json!({}), defaults_patch: None, resolved: vec![jdk_field.into()] });
    } else {
        let enriched: Vec<Value> = jdks::probe_versions(project, &found).iter().map(jdks::JdkInfo::to_json).collect();
        emit(StreamingPatch { context_patch: json!({"jdks": enriched}), defaults_patch: None, resolved: vec![jdk_field.into()] });
    }
}

/// The slow probes both adapters stream: JDK paths, then their versions, then Gradle / Maven installs.
pub fn stream_installs(project: &Project, jdk_field: &str, gradle_field: &str, maven_field: &str, emit: &mut dyn FnMut(StreamingPatch)) {
    let env = probe::env(project);
    stream_jdks(project, &env, jdk_field, emit);
    let bt = build_tools::detect_build_tools(project, &env);
    let first = |v: &[String]| v.first().cloned().unwrap_or_default();
    emit(StreamingPatch {
        context_patch: json!({"gradleInstalls": bt.gradle_installs, "mavenInstalls": bt.maven_installs}),
        defaults_patch: Some(json!({"typeOptions": {"gradlePath": first(&bt.gradle_installs), "mavenPath": first(&bt.maven_installs)}})),
        resolved: vec![gradle_field.into(), maven_field.into()],
    });
}

/// The slow probes of an adapter that drives one build tool (`maven-goal`, `gradle-task`): the JDKs,
/// then only the installs of `tool` (`mavenInstalls` / `mavenPath` or `gradleInstalls` / `gradlePath`).
pub fn stream_tool_installs(project: &Project, tool: fs::BuildTool, jdk_field: &str, tool_field: &str, emit: &mut dyn FnMut(StreamingPatch)) {
    let env = probe::env(project);
    stream_jdks(project, &env, jdk_field, emit);
    let bt = build_tools::detect_build_tools(project, &env);
    let (context_key, path_key, installs) = match tool {
        fs::BuildTool::Maven => ("mavenInstalls", "mavenPath", bt.maven_installs),
        fs::BuildTool::Gradle => ("gradleInstalls", "gradlePath", bt.gradle_installs),
    };
    let first = installs.first().cloned().unwrap_or_default();
    emit(StreamingPatch {
        context_patch: json!({ context_key: installs }),
        defaults_patch: Some(json!({"typeOptions": { path_key: first }})),
        resolved: vec![tool_field.into()],
    });
}

// ---- editor messages ----

fn error(message: String) -> Value {
    json!({"cmd": "error", "message": message})
}

/// The reply when the project of the edited configuration is not open.
pub fn not_open_reply() -> Vec<Value> {
    vec![error("The project of this configuration is not open.".into())]
}

/// The form's values as a configuration (a cleared name or id does not stop the recompute).
pub fn config_of(msg: &Value, kind: &str) -> Result<RunConfig, String> {
    let mut v = msg.get("config").cloned().filter(Value::is_object).ok_or("no configuration in the message")?;
    for (k, fallback) in [("id", "editor"), ("name", "configuration"), ("type", kind)] {
        if v.get(k).and_then(Value::as_str).is_none_or(str::is_empty) {
            v[k] = json!(fallback);
        }
    }
    if !v.get("typeOptions").is_some_and(Value::is_object) {
        v["typeOptions"] = json!({});
    }
    RunConfig::from_value(v)
}

/// `recomputeClasspath` of the editor page: `classpathComputed`, or the error the page shows.
pub fn recompute_classpath_reply(project: &Project, msg: &Value, kind: &str) -> Vec<Value> {
    let reply = config_of(msg, kind).map_err(classpath::RecomputeError::Failed).and_then(|cfg| classpath::recompute_classpath(project, &cfg, "editor"));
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
            host::log(openidea_plugin::LogLevel::Warn, &format!("recomputeClasspath timed out after 90s. Stderr tail:\n{}", &stderr[from..]));
            let more = if stderr.trim().is_empty() { "" } else { " See the plugin log for the build tool's last output." };
            vec![error(format!("Classpath recompute timed out — click Recompute again.{more}"))]
        }
        Err(e) => {
            host::log(openidea_plugin::LogLevel::Warn, &format!("recomputeClasspath: {e}"));
            vec![error(format!("Classpath recompute failed: {e}"))]
        }
    }
}

/// `validateProjectPath` of the editor page: `projectPathValidated`.
pub fn validate_project_path_reply(project: &Project, msg: &Value) -> Vec<Value> {
    let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("");
    let fs = fs::Fs::new(project);
    vec![build_path::validate_build_project_path(&fs, s("projectPath"), s("buildTool")).reply(s("fieldKey"))]
}
