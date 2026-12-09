//! Quick build actions of a configuration's context menu: Maven / Gradle clean, build and test,
//! npm install / update / prune, pip and `go` commands (port of `src/services/buildActions.ts` and
//! `runBuildActionFor` / `runNpmActionFor` / `runPythonActionFor` / `runGoActionFor`). An action
//! runs in a terminal tab of the IDE through a script written like the one of a run, so it uses
//! the toolchain (JDK, Node, Python, Go) and the environment of the configuration. Listing the
//! actions never touches the machine; only a click does (the manifest check of the Python ones).

use openidea_plugin::host::{self, Command};
use openidea_plugin::Project;

use crate::adapters::java_shared::fs::{gradle_module_prefix, Fs};
use crate::adapters::java_shared::{gradle_program, java_env, literal, maven_program, path_word, sub_path, BuildOpts};
use crate::adapters::{self, go, npm, python};
use crate::launch::scripts::write_spec;
use crate::launch::{env_files, ids, LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::runs::controller::open_terminal;
use crate::store::{ConfigStore, Loaded};
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::VarCtx;

/// One entry of a configuration's build section: `id` is what the page sends back as
/// `build:<id>`, `label` the menu entry (the command title of the VS Code extension).
pub struct BuildAction {
    pub id: &'static str,
    pub label: &'static str,
}

/// Menu entry plus the words of the task name (`<config> · <task>`).
struct Def {
    id: &'static str,
    label: &'static str,
    task: &'static str,
}

const fn def(id: &'static str, label: &'static str, task: &'static str) -> Def {
    Def { id, label, task }
}

const MAVEN: &[Def] = &[
    def("maven.clean", "Maven: Clean", "Clean"),
    def("maven.build", "Maven: Build (package -DskipTests)", "Build"),
    def("maven.test", "Maven: Test", "Test"),
];
const GRADLE: &[Def] = &[
    def("gradle.clean", "Gradle: Clean", "Clean"),
    def("gradle.build", "Gradle: Build (assemble)", "Build"),
    def("gradle.test", "Gradle: Test", "Test"),
];
const NPM: &[Def] = &[def("npm.install", "npm: Install", "install"), def("npm.update", "npm: Update", "update"), def("npm.prune", "npm: Prune", "prune")];
const PYTHON: &[Def] = &[
    def("python.installEditable", "pip: Install (editable)", "install (editable)"),
    def("python.installRequirements", "pip: Install requirements.txt", "install requirements"),
    def("python.upgrade", "pip: Upgrade dependencies", "upgrade dependencies"),
    def("python.freeze", "pip: Freeze (lockfile snapshot)", "freeze (pip freeze)"),
    def("python.list", "pip: List installed packages", "list installed packages"),
];
const GO: &[Def] = &[
    def("go.modTidy", "go mod tidy", "go mod tidy"),
    def("go.modDownload", "go mod download", "go mod download"),
    def("go.build", "go build ./...", "go build ./..."),
    def("go.test", "go test ./...", "go test ./..."),
];

/// Types whose `typeOptions` carry a `buildTool` (the others have no Maven / Gradle context).
const BUILD_TOOL_TYPES: [&str; 4] = ["spring-boot", "java", "quarkus", "tomcat"];

/// `resolveBuildContext`'s tool: `maven` / `gradle` from the `buildTool` option (Tomcat `none`,
/// a Java configuration without one, and any other value give nothing).
fn build_tool(cfg: &RunConfig) -> Option<&'static str> {
    if !BUILD_TOOL_TYPES.contains(&cfg.kind()) {
        return None;
    }
    match cfg.opt_str("buildTool") {
        "maven" => Some("maven"),
        "gradle" => Some("gradle"),
        _ => None,
    }
}

fn is_package_manager(pm: &str) -> bool {
    matches!(pm, "npm" | "yarn" | "pnpm")
}

fn defs(cfg: &RunConfig) -> &'static [Def] {
    match build_tool(cfg) {
        Some("maven") => return MAVEN,
        Some(_) => return GRADLE,
        None => {}
    }
    match cfg.kind() {
        "npm" if is_package_manager(cfg.opt("packageManager").and_then(|v| v.as_str()).unwrap_or("npm")) => NPM,
        // Which manifest the project has is checked when an action is clicked, not on every render.
        "python" => PYTHON,
        "go" => GO,
        _ => &[],
    }
}

/// The build section of `cfg`'s context menu. Pure: no file is read.
pub fn actions_for(cfg: &RunConfig, _project: &Project) -> Vec<BuildAction> {
    defs(cfg).iter().map(|d| BuildAction { id: d.id, label: d.label }).collect()
}

/// Which manifests the Python project has (`resolvePythonContext.manifestKind`).
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Manifest {
    pub pyproject: bool,
    pub requirements: bool,
}

fn project_dir(cfg: &RunConfig, root: &str, p: Platform) -> String {
    // Tomcat builds `buildProjectPath` (the thing being built), not the deployed app.
    let build_path = cfg.opt_str("buildProjectPath");
    let rel = if cfg.kind() == "tomcat" && !build_path.is_empty() { build_path } else { cfg.project_path() };
    p.join(root, rel)
}

fn vars_for(root: &str, dir: &str, p: Platform) -> VarCtx {
    VarCtx { workspace_folder: root.to_string(), cwd: dir.to_string(), platform: p }
}

fn spec(cwd: Word, program: Word, args: Vec<Word>) -> LaunchSpec {
    LaunchSpec { cwd, env: vec![], path_prepend: vec![], program, args, files: vec![], on_exit: None }
}

fn words(args: &[&str]) -> Vec<Word> {
    args.iter().map(|a| Word::lit(a)).collect()
}

/// `buildCommandFor` with the context of `resolveBuildContext`: cwd (the build root when set),
/// binary, JDK.
fn jvm_spec(cfg: &RunConfig, tool: &str, action: &str, root: &str, p: Platform) -> LaunchSpec {
    let o = BuildOpts::of(cfg);
    let dir = project_dir(cfg, root, p);
    let pre = vars_for(root, &dir, p);
    let has_build_root = !o.build_root.is_empty();
    let cwd = if o.build_root.trim().is_empty() { Word::lit(&dir) } else { path_word(&o.build_root, &pre) };
    let vars = VarCtx { cwd: literal(&cwd).unwrap_or_else(|| dir.clone()), ..pre };
    let verb = action.rsplit('.').next().unwrap_or("");
    let (program, args) = if tool == "maven" {
        let args = match verb {
            "clean" => words(&["clean"]),
            // `package` without tests: the fastest way to an artifact; Test is its own action.
            "build" => words(&["package", "-DskipTests"]),
            _ => words(&["test"]),
        };
        (maven_program(&o.maven_path, &vars), args)
    } else {
        let prefix = if has_build_root { literal(&cwd).map(|r| gradle_module_prefix(&r, &dir)).unwrap_or_default() } else { String::new() };
        let prefix = if prefix.is_empty() { String::new() } else { format!("{prefix}:") };
        let task = match verb {
            "clean" => "clean",
            // `assemble` builds without the tests, which `build` would run.
            "build" => "assemble",
            _ => "test",
        };
        (gradle_program(&o.gradle_command, &o.gradle_path, &vars), vec![Word::lit("--console=plain"), Word::lit(&format!("{prefix}{task}"))])
    };
    let (env, path_prepend) = java_env(&o.jdk_path, &vars);
    LaunchSpec { env, path_prepend, ..spec(cwd, program, args) }
}

/// The launch of one action on a machine with `root` as the project, `p` as the platform and
/// `manifest` as the Python project's files. Never touches the machine.
pub(crate) fn spec_for(cfg: &RunConfig, action: &str, root: &str, p: Platform, manifest: Manifest) -> Result<LaunchSpec, String> {
    if !defs(cfg).iter().any(|d| d.id == action) {
        return Err(format!("\"{}\" has no build action {action}", cfg.name()));
    }
    let dir = project_dir(cfg, root, p);
    let vars = vars_for(root, &dir, p);
    let verb = action.split_once('.').map_or("", |(_, v)| v);
    if let Some(tool) = build_tool(cfg) {
        return Ok(jvm_spec(cfg, tool, action, root, p));
    }
    match cfg.kind() {
        "npm" => {
            let pm = cfg.opt("packageManager").and_then(|v| v.as_str()).unwrap_or("npm");
            let node = cfg.opt_str("nodePath").trim();
            let path_prepend = if node.is_empty() { vec![] } else { vec![npm::node_bin_dir(node, &vars)] };
            Ok(LaunchSpec { path_prepend, ..spec(Word::lit(&dir), Word::lit(&p.tool(pm)), words(&[verb])) })
        }
        "python" => {
            let args: &[&str] = match verb {
                "installEditable" if !manifest.pyproject => {
                    return Err(format!("\"{}\" project has no pyproject.toml at {dir}. Try \"Install requirements\" instead.", cfg.name()));
                }
                "installRequirements" if !manifest.requirements => {
                    return Err(format!("\"{}\" project has no requirements.txt at {dir}. Try \"Install (editable)\" instead.", cfg.name()));
                }
                "installEditable" => &["-m", "pip", "install", "-e", "."],
                "installRequirements" => &["-m", "pip", "install", "-r", "requirements.txt"],
                "upgrade" if manifest.requirements && !manifest.pyproject => &["-m", "pip", "install", "--upgrade", "-r", "requirements.txt"],
                "upgrade" => &["-m", "pip", "install", "--upgrade", "-e", "."],
                "freeze" => &["-m", "pip", "freeze"],
                _ => &["-m", "pip", "list"],
            };
            Ok(spec(Word::lit(&dir), python::interpreters::program(cfg.opt_str("pythonPath"), &vars), words(args)))
        }
        _ => {
            let args: &[&str] = match verb {
                "modTidy" => &["mod", "tidy"],
                "modDownload" => &["mod", "download"],
                "build" => &["build", "./..."],
                _ => &["test", "./..."],
            };
            let go_path = cfg.opt_str("goPath").trim();
            if go_path.is_empty() {
                return Ok(spec(Word::lit(&dir), Word::lit(&p.tool("go")), words(args)));
            }
            let goroot = go::without_trailing_sep(path_word(go_path, &vars));
            Ok(LaunchSpec {
                env: vec![("GOROOT".to_string(), goroot.clone())],
                path_prepend: vec![sub_path(&goroot, "bin", p)],
                ..spec(Word::lit(&dir), sub_path(&goroot, &format!("bin/{}", p.tool("go")), p), words(args))
            })
        }
    }
}

/// [`spec_for`] for the machine of `project`: the Python actions look for `pyproject.toml` and
/// `requirements.txt` in the project folder.
pub fn action_spec(cfg: &RunConfig, action: &str, project: &Project) -> Result<LaunchSpec, String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let p = platform::current();
    spec_for(cfg, action, &root, p, manifest_of(cfg, project, &root, p))
}

fn manifest_of(cfg: &RunConfig, project: &Project, root: &str, p: Platform) -> Manifest {
    if cfg.kind() != "python" {
        return Manifest::default();
    }
    let _task = host::begin_task("Checking the Python project", false);
    let fs = Fs::new(project);
    let dir = project_dir(cfg, root, p);
    Manifest { pyproject: fs.exists(&fs.child(&dir, "pyproject.toml")), requirements: fs.exists(&fs.child(&dir, "requirements.txt")) }
}

/// The name of the terminal tab (`<config> · <task>`, the task name of the VS Code extension).
fn title(cfg: &RunConfig, d: &Def) -> String {
    let task = if d.id.starts_with("npm.") { format!("{} {}", cfg.opt_str("packageManager"), d.task) } else { d.task.to_string() };
    let mut name = String::new();
    for c in cfg.name().chars().map(|c| if c.is_control() { ' ' } else { c }) {
        if name.len() + c.len_utf8() > 150 {
            break;
        }
        name.push(c);
    }
    format!("{} \u{b7} {task}", name.trim())
}

/// Runs `action` of the configuration `cfg_id` in a terminal tab. A still-running action of the
/// same configuration is focused by the host, not started twice (same terminal key).
pub fn run_action(cfg_id: &str, action: &str, project: &Project) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let file = match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f,
        Loaded::Missing => return Err("no run.json".into()),
        Loaded::Broken { error, .. } => return Err(error),
    };
    let (configs, _) = file.configs();
    let ide_id = ids::ide_ids(&configs).into_iter().find(|(c, _)| c == cfg_id).map(|(_, i)| i).ok_or_else(|| format!("unknown configuration {cfg_id}"))?;
    let cfg = configs.iter().find(|c| c.id() == cfg_id).ok_or_else(|| format!("unknown configuration {cfg_id}"))?;
    if adapters::adapter(cfg.kind()).is_none() {
        return Err(adapters::unsupported_message(cfg.kind()));
    }
    let Some(d) = defs(cfg).iter().find(|d| d.id == action) else {
        return Err(format!("\"{}\" has no build action {action}: not available for this configuration", cfg.name()));
    };
    let p = platform::current();
    let ctx = LaunchCtx {
        ide_id: ide_id.clone(),
        workspace_folder_name: root.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string(),
        root: root.clone(),
        platform: p,
    };
    let spec = spec_for(cfg, action, &root, p, manifest_of(cfg, project, &root, p))?;
    // A user action: env files outside the project are read now, like a start does.
    env_files::prefetch(project, cfg, &root);
    let title = title(cfg, d);
    let safe: String = action.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    let script = write_spec(project, cfg, &format!("{ide_id}_action-{safe}"), spec, &title, &ctx)?;
    let cmd = Command::new(p.shell_program()).args(p.launcher_args(&script));
    open_terminal(&format!("action:{ide_id}:{action}"), &title, &cmd).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
