//! `recomputeClasspath.ts`: the runtime classpath from Maven (`dependency:build-classpath`) or
//! Gradle (an init script printing `sourceSets.main.runtimeClasspath`).
//!
//! The build tool runs behind a `host::start` handle polled under a progress task (`crate::proc`):
//! each poll renews the task budget, and our own 90 s cap (the TS timeout) kills it. It runs
//! through a launch script (`launch::render_script`) in the platform shell, so the program, `cd`, `JAVA_HOME` and the helper file are the same words a launch uses. The Java
//! extension shortcut of the TS code does not exist here.

use std::sync::LazyLock;

use openidea_plugin::host::{self, Task};
use openidea_plugin::Project;
use regex::Regex;

use super::detect::{gradle_module_prefix, BuildTool, Fs};
use super::{gradle_program, java_env, maven_program, opts, path_word};
use crate::launch::{render_script, LaunchSpec};
use crate::model::RunConfig;
use crate::proc::{run_script_watched, WatchError};
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::util::shell::{Seg, Word};
use crate::vars::VarCtx;

/// The init script of `gradleClasspath` (configuration-cache safe), verbatim.
const INIT_SCRIPT: &str = "
    allprojects {
      def __runtimeCp = project.files({
        def ss = project.extensions.findByName('sourceSets')
        if (ss != null && ss.findByName('main') != null) {
          return ss.main.runtimeClasspath
        }
        def cfg = project.configurations.findByName('runtimeClasspath')
        return cfg != null ? cfg : project.files()
      })
      tasks.register('__printRuntimeClasspath') {
        inputs.files(__runtimeCp)
        def cpPathProvider = project.provider { __runtimeCp.asPath }
        doLast {
          println 'RCM_CP_BEGIN'
          println cpPathProvider.get()
          println 'RCM_CP_END'
        }
      }
    }
  ";

static SENTINELS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"RCM_CP_BEGIN\s*\n([\s\S]*?)\n?RCM_CP_END").expect("regex"));

fn literal(w: &Word) -> Option<String> {
    w.0.iter()
        .map(|s| match s {
            Seg::Lit(l) => Some(l.as_str()),
            Seg::Env(_) => None,
        })
        .collect()
}

/// `detectEffectiveBuildTool`: the build files at the build root decide; with both (or neither)
/// the configured tool stays.
fn effective_build_tool(fs: &Fs, root: &str, claimed: BuildTool) -> BuildTool {
    let has_pom = fs.exists(&fs.child(root, "pom.xml"));
    let has_gradle = fs.exists(&fs.child(root, "build.gradle")) || fs.exists(&fs.child(root, "build.gradle.kts"));
    match (has_pom, has_gradle) {
        (true, false) => BuildTool::Maven,
        (false, true) => BuildTool::Gradle,
        _ => claimed,
    }
}

/// `<plugin_dir>/launch-<fnv(root)>-<helper>_<suffix>`.
fn helper_file(root: &str, helper: &str, suffix: &str) -> Result<String, String> {
    let dir = host::fs::plugin_dir().map_err(|e| format!("plugin directory: {e}"))?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    Ok(format!("{dir}{sep}launch-{}-{helper}_{suffix}", fnv1a64_hex(root)))
}

/// Our cap on one build-tool run (`RECOMPUTE_TIMEOUT_MS` of `recomputeClasspath.ts`).
pub const RECOMPUTE_TIMEOUT_MS: u64 = 90_000;

/// The message of the TS `RecomputeTimeoutError`.
pub fn timeout_message(command: &str, timeout_ms: u64, partial_stderr: &str) -> String {
    let mut m = format!(
        "{command} did not finish within {}s. The Gradle/Maven daemon is probably starting up for the first time — \
         this can take 60-120 s on a cold build. Click \"Recompute classpath\" again; the daemon will be warm from this \
         attempt and the retry usually finishes in a few seconds. ",
        (timeout_ms + 500) / 1000
    );
    if !partial_stderr.trim().is_empty() {
        let mut from = partial_stderr.len().saturating_sub(800);
        while !partial_stderr.is_char_boundary(from) {
            from += 1;
        }
        m.push_str(&format!("\n\nLast output:\n{}", &partial_stderr[from..]));
    }
    m
}

/// Why a recompute gave no classpath.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecomputeError {
    /// The build tool ran past [`RECOMPUTE_TIMEOUT_MS`] and was killed.
    TimedOut { command: String, stderr: String },
    Failed(String),
}

impl std::fmt::Display for RecomputeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecomputeError::TimedOut { command, stderr } => f.write_str(&timeout_message(command, RECOMPUTE_TIMEOUT_MS, stderr)),
            RecomputeError::Failed(m) => f.write_str(m),
        }
    }
}

impl From<String> for RecomputeError {
    fn from(m: String) -> Self {
        RecomputeError::Failed(m)
    }
}

/// Runs the build tool behind a `host::start` handle polled under `task` (see `crate::proc`).
fn run(project: &Project, spec: &LaunchSpec, p: Platform, task: &Task) -> Result<String, RecomputeError> {
    let shown = spec.program.render(p);
    let script = render_script(spec, "Recompute classpath", p);
    let out = match run_script_watched(project, &script, task, RECOMPUTE_TIMEOUT_MS) {
        Ok(o) => o,
        Err(WatchError::TimedOut { stderr }) => return Err(RecomputeError::TimedOut { command: shown, stderr }),
        Err(WatchError::Cancelled) => return Err(RecomputeError::Failed(format!("{shown} was cancelled"))),
        Err(WatchError::Host(e)) => return Err(RecomputeError::Failed(e)),
    };
    match out.status {
        Some(0) => Ok(out.stdout),
        code => {
            let code = code.map_or_else(|| "with a signal".to_string(), |c| c.to_string());
            Err(RecomputeError::Failed(format!("{shown} exited {code}: {}", out.stderr.trim())))
        }
    }
}

/// Recomputes the classpath of `cfg`; `helper` names the helper files (`launch-<h>-<helper>_…`).
pub fn recompute_classpath(project: &Project, cfg: &RunConfig, helper: &str) -> Result<String, RecomputeError> {
    let progress = host::begin_task(&format!("Recomputing classpath of {}", cfg.name()), true);
    let p = platform::current();
    let fs = Fs::new(project);
    let root = fs.root.clone();
    let o = opts(cfg);
    let project_dir = p.join(&root, cfg.project_path());
    let vars = VarCtx { workspace_folder: root.clone(), cwd: project_dir.clone(), platform: p };
    let build_root = if o.build_root.trim().is_empty() { Word::lit(&project_dir) } else { path_word(&o.build_root, &vars) };
    let build_root_lit = literal(&build_root);
    let claimed = if o.build_tool == "gradle" { BuildTool::Gradle } else { BuildTool::Maven };
    let effective = build_root_lit.as_deref().map_or(claimed, |r| effective_build_tool(&fs, r, claimed));
    if effective != claimed {
        host::log(openidea_plugin::LogLevel::Warn, &format!("buildTool was {} but the build root looks like {}; using {}.", claimed.as_str(), effective.as_str(), effective.as_str()));
    }
    let (env, path_prepend) = java_env(&o, &vars);
    let w = Word::lit;
    match effective {
        BuildTool::Maven => {
            // Run from the module: Maven resolves the reactor parent on its own.
            let out_file = if p.is_windows() { Some(helper_file(&root, helper, "cp.txt")?) } else { None };
            let target = out_file.clone().unwrap_or_else(|| "/dev/stdout".to_string());
            let args = vec![w("-q"), w("dependency:build-classpath"), w("-DincludeScope=runtime"), w(&format!("-Dmdep.outputFile={target}"))];
            let spec = LaunchSpec { cwd: w(&project_dir), env, path_prepend, program: maven_program(&o, &vars), args, files: vec![], on_exit: None };
            let stdout = run(project, &spec, p, &progress)?;
            let deps = match out_file {
                Some(f) => host::fs::read_file(&f).map_err(|e| format!("{f}: {e}"))?,
                None => stdout,
            };
            let deps = deps.trim();
            let classes = p.join(&project_dir, "target/classes");
            Ok(if deps.is_empty() { classes } else { format!("{classes}{}{deps}", p.path_list_sep()) })
        }
        BuildTool::Gradle => {
            let init = helper_file(&root, helper, "cpinit.gradle")?;
            let prefix = gradle_module_prefix(build_root_lit.as_deref().unwrap_or(&project_dir), &project_dir);
            let task = format!("{prefix}{}__printRuntimeClasspath", if prefix.is_empty() { "" } else { ":" });
            let args = vec![w("-q"), w("--console=plain"), w("--init-script"), w(&init), w(&task)];
            let files = vec![(init.clone(), INIT_SCRIPT.to_string())];
            let spec = LaunchSpec { cwd: build_root, env, path_prepend, program: gradle_program(&o, &vars), args, files, on_exit: None };
            let stdout = run(project, &spec, p, &progress)?.replace("\r\n", "\n");
            let raw = SENTINELS.captures(&stdout).and_then(|c| c.get(1)).map_or("", |m| m.as_str()).trim().to_string();
            Ok(if raw.is_empty() { "build/classes/java/main".to_string() } else { raw })
        }
    }
}
