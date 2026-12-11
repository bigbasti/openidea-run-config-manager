//! Script files in the plugin directory and the IDE execution configuration list.

use openidea_plugin::{
    Error, OutputMode, PluginExecutionConfiguration, PluginLaunchConfiguration, PluginRunConfiguration, Project,
    host,
};

use super::{LaunchCtx, LaunchSpec, PidFile, Variant, render_launch_with_debug};
use crate::adapters;
use crate::caps;
use crate::envfile::parse_dotenv;
use crate::launch::{env_files, ids};
use crate::model::RunConfig;
use crate::store::{ConfigStore, Loaded};
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::resolve;

const MAX_NAME: usize = 128;

fn log(level: openidea_plugin::LogLevel, msg: &str) {
    host::log(level, msg);
}

/// `<plugin_dir>/launch-<fnv1a64 of root>-<ide_id>.<sh|ps1>` (the SDK cannot create directories).
pub fn script_path(root: &str, ide_id: &str, p: Platform) -> Result<String, Error> {
    let dir = host::fs::plugin_dir()?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    Ok(format!("{dir}{sep}launch-{}-{ide_id}.{}", fnv1a64_hex(root), p.script_ext()))
}

/// The run's pid file `<plugin_dir>/launch-<fnv(root)>-<file_id>_pid` (`_` never appears in ide
/// ids; `file_id` is the ide id, or `<ide-id>.watch`).
pub fn pid_path(root: &str, file_id: &str) -> Result<String, Error> {
    let dir = host::fs::plugin_dir()?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    Ok(format!("{dir}{sep}launch-{}-{file_id}_pid", fnv1a64_hex(root)))
}

pub(crate) fn project_for(root: &str) -> Option<Project> {
    host::projects().ok()?.into_iter().find(|p| p.root().is_ok_and(|r| r == root))
}

/// Env files in order, then the config's `env`, then the adapter's. Later wins in the shell.
pub fn env_for(cfg: &RunConfig, project: &Project, spec_env: Vec<(String, Word)>) -> Vec<(String, Word)> {
    let root = project.root().unwrap_or_default();
    let vars = env_files::vars_for(cfg, &root);
    let mut out = Vec::new();
    for file in cfg.env_files() {
        // Never probes: a file outside the project comes from the cache a start filled.
        match env_files::read_cached(project, &file, &vars, &root) {
            // Values are literal: dotenv files are not expanded (as `parseDotEnv` in the TS code).
            Ok(text) => out.extend(parse_dotenv(&text).into_iter().map(|(k, v)| (k, Word::lit(&v)))),
            Err(e) => log(openidea_plugin::LogLevel::Warn, &format!("env file {file} skipped: {e}")),
        }
    }
    out.extend(cfg.env().into_iter().map(|(k, v)| (k, resolve(&v, &vars))));
    out.extend(spec_env);
    out
}

fn write_with(project: &Project, cfg: &RunConfig, ide_id: &str, ctx: &LaunchCtx, watch: bool) -> Result<String, String> {
    let adapter = adapters::adapter(cfg.kind()).ok_or_else(|| adapters::unsupported_message(cfg.kind()))?;
    let spec = if watch {
        adapter.watch_launch(cfg, ctx).ok_or_else(|| "no watch launch".to_string())?
    } else {
        adapter.launch(cfg, ctx)?
    };
    // The start-time branch: what the configuration's run was started with (debug and / or
    // monitoring), else the debug branch. One that cannot be built is left out (the start reports
    // its error). The variant comes from the run record, so a listing during a monitored run
    // writes the same script the start wrote.
    let record = crate::runs::RunState::load(&ctx.root).get(cfg.id()).cloned();
    let variant = match record.as_ref() {
        Some(r) if r.monitor_port.is_some() => Variant::monitor(r.debug, r.monitor_port.unwrap_or_default()),
        Some(r) if r.net_port.is_some() => Variant::network(r.debug, r.net_port.unwrap_or_default()),
        _ => Variant::DEBUG,
    };
    let debug = if watch {
        None
    } else {
        match adapter.variant_launch(cfg, ctx, variant) {
            Some(Ok(spec)) => Some(spec),
            Some(Err(e)) => {
                log(openidea_plugin::LogLevel::Info, &format!("debug launch of {} left out: {e}", cfg.id()));
                None
            }
            None => None,
        }
    };
    let id = if watch { format!("{ide_id}.watch") } else { ide_id.to_string() };
    // The nonce of the configuration's run, so a listing rewrites the script a start wrote unchanged.
    let nonce = record.map(|r| r.launch_nonce).filter(|n| !n.is_empty());
    let pid = match nonce {
        Some(nonce) => Some(PidFile { path: pid_path(&ctx.root, &id).map_err(|e| e.to_string())?, nonce }),
        None => None,
    };
    write_with_debug(project, cfg, &id, spec, debug, cfg.name(), ctx, pid.as_ref())
}

/// Writes `spec` (with the env files and `env` of `cfg` in front of the spec's own env) as the
/// script `launch-<fnv(root)>-<file_id>.<sh|ps1>` and returns its path. `title` is the script's
/// first comment.
pub fn write_spec(project: &Project, cfg: &RunConfig, file_id: &str, spec: LaunchSpec, title: &str, ctx: &LaunchCtx) -> Result<String, String> {
    write_spec_with(project, cfg, file_id, spec, title, ctx, None)
}

fn write_spec_with(project: &Project, cfg: &RunConfig, file_id: &str, spec: LaunchSpec, title: &str, ctx: &LaunchCtx, pid: Option<&PidFile>) -> Result<String, String> {
    write_with_debug(project, cfg, file_id, spec, None, title, ctx, pid)
}

#[allow(clippy::too_many_arguments)]
fn write_with_debug(project: &Project, cfg: &RunConfig, file_id: &str, spec: LaunchSpec, debug: Option<LaunchSpec>, title: &str, ctx: &LaunchCtx, pid: Option<&PidFile>) -> Result<String, String> {
    let with_env = |spec: LaunchSpec| LaunchSpec { env: env_for(cfg, project, spec.env.clone()), ..spec };
    let spec = with_env(spec);
    let debug = debug.map(with_env);
    let text = render_launch_with_debug(&spec, debug.as_ref(), title, ctx.platform, pid);
    let path = script_path(&ctx.root, file_id, ctx.platform).map_err(|e| e.to_string())?;
    if ctx.platform.is_windows() {
        host::fs::write_bytes(&path, text.as_bytes())
    } else {
        host::fs::write_file(&path, &text)
    }
    .map_err(|e| format!("{path}: {e}"))?;
    Ok(path)
}

pub fn write_script(cfg: &RunConfig, ide_id: &str, ctx: &LaunchCtx, watch: bool) -> Result<String, String> {
    let project = project_for(&ctx.root).ok_or_else(|| format!("project {} not found", ctx.root))?;
    write_with(&project, cfg, ide_id, ctx, watch)
}

/// Single line, no NUL/control characters, at most 128 chars on a char boundary.
fn ide_name(name: &str, suffix: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let clean = clean.trim();
    let keep = MAX_NAME - suffix.chars().count();
    let mut out: String = clean.chars().take(keep).collect();
    out.push_str(suffix);
    out
}

fn entry(id: &str, name: String, path: &str, p: Platform, debugger: Option<openidea_plugin::Debugger>) -> PluginExecutionConfiguration {
    PluginExecutionConfiguration {
        launch: PluginLaunchConfiguration {
            config: PluginRunConfiguration {
                id: id.to_string(),
                name,
                program: p.shell_program().to_string(),
                args: p.launcher_args(path),
                cwd: None,
                test: false,
                framework: None,
            },
            env: Vec::new(),
            debugger,
        },
        output_mode: OutputMode::Pty,
    }
}

/// One entry per launchable configuration (plus `<id>.watch` runs). A configuration that
/// cannot be launched is left out and logged; it never empties the list.
pub fn execution_list(project: &Project) -> Vec<PluginExecutionConfiguration> {
    let p = platform::current();
    if !caps::granted(p.shell_capability()) {
        return Vec::new();
    }
    let Ok(root) = project.root() else { return Vec::new() };
    let file = match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f,
        _ => return Vec::new(),
    };
    let (configs, _) = file.configs();
    let base = LaunchCtx {
        ide_id: String::new(),
        workspace_folder_name: root.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string(),
        root,
        platform: p,
    };
    let mut out = Vec::new();
    for (cfg, (_, ide_id)) in configs.iter().zip(ids::ide_ids(&configs)) {
        let ctx = LaunchCtx { ide_id: ide_id.clone(), root: base.root.clone(), workspace_folder_name: base.workspace_folder_name.clone(), platform: base.platform };
        match write_with(project, cfg, &ide_id, &ctx, false) {
            Ok(path) => {
                let debugger = adapters::adapter(cfg.kind()).and_then(|a| a.debugger(cfg)).and_then(|k| k.debugger());
                out.push(entry(&ide_id, ide_name(cfg.name(), ""), &path, p, debugger));
            }
            Err(e) => {
                log(openidea_plugin::LogLevel::Warn, &format!("configuration {} not launchable: {e}", cfg.id()));
                continue;
            }
        }
        let watch_id = format!("{ide_id}.watch");
        let has_watch = adapters::adapter(cfg.kind()).is_some_and(|a| a.watch_launch(cfg, &ctx).is_some());
        if has_watch {
            match write_with(project, cfg, &ide_id, &ctx, true) {
                Ok(path) => out.push(entry(&watch_id, ide_name(cfg.name(), " (watch)"), &path, p, None)),
                Err(e) => log(openidea_plugin::LogLevel::Warn, &format!("watch of {} skipped: {e}", cfg.id())),
            }
        }
    }
    // Files of configurations that are gone: emptied (a plugin-directory name check, no probe).
    super::cleanup::prune_scripts(&base.root, &configs);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::{render_launch, render_script};
    use crate::util::platform::set_for_test;
    use crate::util::shell::Seg;
    use openidea_plugin::mock::MockHost;
    use serde_json::json;

    const BOTH: [Platform; 2] = [Platform::Mac, Platform::Windows];

    fn setup() -> (MockHost, Project) {
        let host = MockHost::install();
        host.set_project_root(Some("/p"));
        caps::set(&["process:sh".to_string(), "process:powershell".to_string()]);
        let project = host.invocation().project().expect("project");
        (host, project)
    }

    fn cc(id: &str, cmd: &str) -> serde_json::Value {
        json!({"id":id,"name":id,"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":cmd,"cwd":"","shell":"default","interactive":false}})
    }

    fn put(h: &MockHost, entries: Vec<serde_json::Value>) {
        let text = json!({"version":"1.1.0","configurations":entries}).to_string();
        h.add_file(".vscode/run.json", &text);
    }

    fn spec() -> LaunchSpec {
        LaunchSpec {
            cwd: Word::lit("/p"),
            env: vec![("A".into(), Word::lit("1")), ("B".into(), Word::lit("1")), ("B".into(), Word::lit("2"))],
            path_prepend: vec![],
            program: Word::lit("node"),
            args: vec![Word::lit("x.js")],
            files: vec![],
            on_exit: None,
        }
    }

    fn pos(hay: &str, needles: &[&str]) {
        let mut at = 0;
        for n in needles {
            let i = hay[at..].find(n).unwrap_or_else(|| panic!("{n:?} not found in order in:\n{hay}"));
            at += i + n.len();
        }
    }

    #[test]
    fn script_renders_env_order_and_path() {
        let mut s = spec();
        s.path_prepend = vec![Word::lit("/opt/node/bin")];
        let t = render_script(&s, "T", Platform::Mac);
        assert!(t.starts_with("#!/bin/sh\n# T\n"));
        pos(&t, &["cd '/p' || exit 1", "export A='1'", "export B='1'", "export B='2'", "export PATH='/opt/node/bin':\"$PATH\"", "exec 'node' 'x.js'"]);
    }

    #[test]
    fn script_renders_env_order_and_path_windows() {
        let mut s = spec();
        s.cwd = Word::lit("C:\\p");
        s.path_prepend = vec![Word::lit("C:\\node")];
        let t = render_script(&s, "T", Platform::Windows);
        assert!(t.starts_with('\u{feff}'));
        pos(&t, &["# T", "Legacy", "Set-Location -LiteralPath 'C:\\p'", "$env:A = '1'", "$env:B = '1'", "$env:B = '2'", "$env:PATH = 'C:\\node' + ';' + $env:PATH", "& 'node' 'x.js'"]);
        assert!(t.trim_end().ends_with("exit $LASTEXITCODE"));
    }

    #[test]
    fn on_exit_unix_traps_and_windows_finally() {
        let mut s = spec();
        s.on_exit = Some((Word::lit("docker"), vec![Word::lit("stop"), Word::lit("a b")]));
        let u = render_script(&s, "T", Platform::Mac);
        pos(&u, &["'node' 'x.js' <&0 & child=$!", "trap 'kill \"$child\" 2>/dev/null; wait \"$child\"; '\\''docker'\\'' '\\''stop'\\'' '\\''a b'\\''; exit 143' TERM INT HUP", "wait \"$child\"; status=$?", "'docker' 'stop' 'a b'", "exit $status"]);
        assert!(!u.contains("exec"));
        let w = render_script(&s, "T", Platform::Windows);
        pos(&w, &["try {", "& 'node' 'x.js'", "} finally {", "& 'docker' 'stop'", "}"]);
    }

    #[test]
    fn title_and_nul_cannot_break_out() {
        let mut s = spec();
        s.args = vec![Word::lit("a\0b")];
        for p in BOTH {
            let t = render_script(&s, "evil\nrm -rf /\r\n", p);
            assert!(!t.contains('\0'));
            assert!(!t.lines().any(|l| l.starts_with("rm -rf")));
        }
    }

    #[test]
    fn invalid_env_names_are_skipped() {
        let mut s = spec();
        s.env = vec![("A B; rm".into(), Word::lit("1")), ("OK".into(), Word::lit("1"))];
        for p in BOTH {
            let t = render_script(&s, "T", p);
            assert!(!t.contains("rm"), "{t}");
            assert!(t.contains("OK"));
        }
    }

    #[test]
    fn windows_entries_use_powershell() {
        let (h, p) = setup();
        put(&h, vec![cc("a", "dir")]);
        set_for_test(Platform::Windows);
        let list = execution_list(&p);
        assert_eq!(list.len(), 1);
        let c = &list[0].launch.config;
        assert_eq!(c.program, "powershell");
        assert_eq!(&c.args[..6], &["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]);
        assert!(c.args[6].ends_with(".ps1"));
        let text = host::fs::read_bytes(&c.args[6]).unwrap();
        assert!(String::from_utf8(text).unwrap().starts_with('\u{feff}'));
    }

    #[test]
    fn missing_shell_capability_gives_empty_list() {
        for plat in BOTH {
            let (h, p) = setup();
            put(&h, vec![cc("a", "ls")]);
            set_for_test(plat);
            caps::set(&["process:other".to_string()]);
            assert!(execution_list(&p).is_empty());
            // Only the other platform's shell granted: still empty.
            caps::set(&[if plat.is_windows() { "process:sh" } else { "process:powershell" }.to_string()]);
            assert!(execution_list(&p).is_empty());
        }
    }

    #[test]
    fn one_bad_config_does_not_drop_others() {
        for plat in BOTH {
            let (h, p) = setup();
            let mut unknown = cc("u", "x");
            unknown["type"] = json!("nope");
            let mut notype = cc("nt", "x");
            notype.as_object_mut().unwrap().remove("type");
            put(&h, vec![cc("good", "ls"), unknown, cc("empty", "  "), notype, cc("nul\0id", "ls")]);
            set_for_test(plat);
            let list = execution_list(&p);
            let ids: Vec<&str> = list.iter().map(|e| e.launch.config.id.as_str()).collect();
            assert_eq!(ids, ["rcm-good", "rcm-nul-id"], "{plat:?}");
            for e in &list {
                assert_eq!(e.launch.config.program, plat.shell_program());
                assert_eq!(e.launch.config.args.len(), if plat.is_windows() { 7 } else { 1 });
                assert_eq!(e.output_mode, OutputMode::Pty);
                assert!(e.launch.env.is_empty() && e.launch.debugger.is_none() && e.launch.config.cwd.is_none());
            }
        }
    }

    #[test]
    fn names_are_clean_and_short() {
        let (h, p) = setup();
        let mut c = cc("a", "ls");
        c["name"] = json!(format!("{}\nx\0y", "é".repeat(200)));
        put(&h, vec![c]);
        set_for_test(Platform::Mac);
        let n = &execution_list(&p)[0].launch.config.name;
        assert_eq!(n.chars().count(), 128);
        assert!(!n.contains(['\n', '\0']));
    }

    #[test]
    fn broken_file_uses_last_good() {
        let (h, p) = setup();
        put(&h, vec![cc("a", "ls")]);
        set_for_test(Platform::Mac);
        assert_eq!(execution_list(&p).len(), 1);
        h.add_file(".vscode/run.json", "{");
        assert_eq!(execution_list(&p).len(), 1);
    }

    #[test]
    fn huge_classpath_stays_in_script() {
        let (h, p) = setup();
        let line = format!("java -cp {}", "x:".repeat(10_000));
        put(&h, vec![cc("a", &line)]);
        for plat in BOTH {
            set_for_test(plat);
            let list = execution_list(&p);
            let args = &list[0].launch.config.args;
            assert_eq!(args.len(), if plat.is_windows() { 7 } else { 1 });
            assert!(args.iter().all(|a| a.len() < 4096));
            let script = host::fs::read_file(args.last().unwrap()).unwrap();
            assert!(script.contains(&line), "{plat:?}");
        }
    }

    #[test]
    fn script_paths_live_in_plugin_dir() {
        let (_h, _p) = setup();
        let dir = host::fs::plugin_dir().unwrap();
        let path = script_path("/p", "rcm-a", Platform::Mac).unwrap();
        assert_eq!(path, format!("{dir}/launch-{}-rcm-a.sh", fnv1a64_hex("/p")));
        assert!(script_path("/p", "rcm-a", Platform::Windows).unwrap().ends_with("-rcm-a.ps1"));
    }

    fn files_spec() -> LaunchSpec {
        let mut s = spec();
        s.files = vec![("/w/a b/conf/x.xml".into(), "it's $HOME \"q\"\nline2\n".into())];
        s
    }

    #[test]
    fn files_are_written_by_the_unix_script() {
        let t = render_script(&files_spec(), "T", Platform::Mac);
        pos(&t, &["mkdir -p '/w/a b/conf'", "printf '%s' ", "> '/w/a b/conf/x.xml'", "cd '/p'"]);
        let dir = std::env::temp_dir().join(format!("rcm-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.to_string_lossy().to_string();
        let mut s = files_spec();
        s.files = vec![(format!("{root}/a b/conf/x.xml"), "it's $HOME \"q\"\nline2\n".into())];
        let t = render_script(&s, "T", Platform::Mac);
        let lines: Vec<&str> = t.split("cd '/p'").next().unwrap().lines().skip(2).collect();
        let st = std::process::Command::new("/bin/sh").arg("-c").arg(lines.join("\n")).status().unwrap();
        assert!(st.success());
        assert_eq!(std::fs::read(dir.join("a b/conf/x.xml")).unwrap(), "it's $HOME \"q\"\nline2\n".as_bytes());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_are_written_by_the_windows_script() {
        let mut s = files_spec();
        s.files = vec![("C:\\w\\conf\\x.xml".into(), "it's".into())];
        let t = render_script(&s, "T", Platform::Windows);
        pos(&t, &[
            "New-Item -ItemType Directory -Force -Path 'C:\\w\\conf' | Out-Null",
            "[System.IO.File]::WriteAllText('C:\\w\\conf\\x.xml', 'it''s', (New-Object System.Text.UTF8Encoding $false))",
            "Set-Location",
        ]);
    }

    fn cfg_with(c: serde_json::Value) -> RunConfig {
        RunConfig::from_value(c).unwrap()
    }

    #[test]
    fn env_files_then_config_env_then_adapter_env() {
        let (h, p) = setup();
        h.add_file("a.env", "A=1\nB=1\n");
        let mut c = cc("a", "env");
        c["envFiles"] = json!(["a.env", "missing.env"]);
        c["env"] = json!({"B": "2", "H": "${userHome}"});
        set_for_test(Platform::Mac);
        let env = env_for(&cfg_with(c), &p, vec![("Z".into(), Word::lit("z"))]);
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["A", "B", "B", "H", "Z"]);
        assert_eq!(env[3].1, Word(vec![Seg::Env("HOME".into())]));
    }

    #[test]
    fn env_file_resolves_against_workspace_root() {
        let (h, p) = setup();
        h.add_file("backend/.env", "A=1\n");
        h.add_file("it's/x.env", "B=2\n");
        h.add_file("y.env", "C=3\n");
        let mut c = cc("a", "env");
        c["projectPath"] = json!("backend");
        c["envFiles"] = json!(["backend/.env", "it's/x.env", "${workspaceFolder}/y.env", "/p/y.env"]);
        set_for_test(Platform::Mac);
        let env = env_for(&cfg_with(c), &p, vec![]);
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["A", "B", "C", "C"]);
    }

    #[test]
    fn env_file_needing_expansion_or_outside_is_skipped_until_read_by_a_start() {
        let (h, p) = setup();
        h.add_file(".env", "A=1\n");
        let mut c = cc("a", "env");
        c["envFiles"] = json!(["${userHome}/.env", "${env:X}/.env", "/etc/x.env", "../x.env", ".env"]);
        set_for_test(Platform::Mac);
        crate::util::calls::reset();
        let env = env_for(&cfg_with(c), &p, vec![]);
        assert_eq!(env.len(), 1);
        assert_eq!(crate::util::calls::count("run_command"), 0);
        let logs: Vec<String> = h.logs().into_iter().map(|(_, m)| m).collect();
        for f in ["${userHome}/.env", "${env:X}/.env", "/etc/x.env", "../x.env"] {
            assert!(logs.iter().any(|m| m.contains(f) && m.contains(crate::launch::env_files::NOT_READ_YET)), "{f}: {logs:?}");
        }
    }

    #[test]
    fn env_file_values_are_literal() {
        let (h, p) = setup();
        h.add_file("a.env", "A=${HOME}x\n");
        let mut c = cc("a", "env");
        c["envFiles"] = json!(["a.env"]);
        for plat in BOTH {
            set_for_test(plat);
            let env = env_for(&cfg_with(c.clone()), &p, vec![]);
            let mut s = spec();
            s.env = env;
            let t = render_script(&s, "T", plat);
            assert!(t.contains("'${HOME}x'"), "{plat:?}: {t}");
        }
        let _ = h;
    }

    fn run_sh(script: &str, stdin: &str, term_after_ms: Option<u64>) -> (String, Option<i32>) {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let dir = std::env::temp_dir().join(format!("rcm-sh-{}-{}", std::process::id(), script.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.sh");
        std::fs::write(&file, script).unwrap();
        let mut child = Command::new("/bin/sh").arg(&file).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut sin = child.stdin.take().unwrap();
        sin.write_all(stdin.as_bytes()).unwrap();
        if let Some(ms) = term_after_ms {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
        }
        drop(sin);
        let out = child.wait_with_output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        (String::from_utf8_lossy(&out.stdout).to_string(), out.status.code())
    }

    fn exit_spec(main: &[&str]) -> LaunchSpec {
        let mut s = spec();
        s.cwd = Word::lit("/tmp");
        s.env = vec![];
        s.program = Word::lit(main[0]);
        s.args = main[1..].iter().map(|a| Word::lit(a)).collect();
        s.on_exit = Some((Word::lit("echo"), vec![Word::lit("ONEXIT")]));
        s
    }

    #[test]
    fn on_exit_runs_once_on_term() {
        let script = render_script(&exit_spec(&["sleep", "5"]), "T", Platform::Mac);
        let (out, code) = run_sh(&script, "", Some(500));
        assert_eq!(out.matches("ONEXIT").count(), 1, "{out}");
        assert_eq!(code, Some(143));
    }

    #[test]
    fn on_exit_normal_path_and_stdin() {
        let script = render_script(&exit_spec(&["head", "-n1"]), "T", Platform::Mac);
        let (out, code) = run_sh(&script, "hello\n", None);
        assert_eq!(out, "hello\nONEXIT\n");
        assert_eq!(code, Some(0));
    }

    #[test]
    fn windows_missing_program_exits_nonzero() {
        let t = render_script(&spec(), "T", Platform::Windows);
        pos(&t, &["& 'node' 'x.js'", "if ($null -eq $LASTEXITCODE) { exit 1 }", "exit $LASTEXITCODE"]);
        let mut s = spec();
        s.on_exit = Some((Word::lit("d"), vec![]));
        assert!(render_script(&s, "T", Platform::Windows).contains("if ($null -eq $code) { $code = 1 }"));
        assert!(render_script(&files_spec(), "T", Platform::Mac).contains(" || exit 1\n"));
    }

    // ---- Task 24: the run's pid file ----

    fn pid(path: &str) -> PidFile {
        PidFile { path: path.into(), nonce: "n1".into() }
    }

    #[test]
    fn pid_file_is_written_before_exec_unix() {
        let u = render_launch(&spec(), "T", Platform::Mac, Some(&pid("/d/launch-x-rcm-a_pid")));
        pos(&u, &[
            "export B='2'",
            "{ echo \"pid=$$\"; echo \"start=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p \"$$\" 2>/dev/null)\"; echo 'nonce=n1'; } > '/d/launch-x-rcm-a_pid' 2>/dev/null",
            "exec 'node' 'x.js'",
        ]);
        // The trap form records the wrapper shell (the group leader: a group kill reaches the
        // program too, and the wrapper's trap still runs the on-exit command).
        let mut s = spec();
        s.on_exit = Some((Word::lit("docker"), vec![Word::lit("stop"), Word::lit("c")]));
        let t = render_launch(&s, "T", Platform::Linux, Some(&pid("/d/p_pid")));
        pos(&t, &["child=$!", "{ echo \"pid=$$\"; echo \"start=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p \"$$\" 2>/dev/null)\"; echo 'nonce=n1'; } > '/d/p_pid' 2>/dev/null", "trap "]);
        assert!(!t.contains("pid=$child"));
        // Without a pid file nothing changes.
        assert_eq!(render_launch(&spec(), "T", Platform::Mac, None), render_script(&spec(), "T", Platform::Mac));
        assert!(!render_script(&spec(), "T", Platform::Mac).contains("_pid"));
    }

    #[test]
    fn pid_file_is_written_before_the_program_windows() {
        let line = "try { Set-Content -LiteralPath 'C:\\d\\launch-x-rcm-a_pid' -Encoding Ascii -Value @(\"pid=$PID\", ('start=' + (Get-Process -Id $PID).StartTime.ToUniversalTime().ToString('o')), 'nonce=n1') } catch { }";
        let w = render_launch(&spec(), "T", Platform::Windows, Some(&pid("C:\\d\\launch-x-rcm-a_pid")));
        pos(&w, &["$env:B = '2'", line, "& 'node' 'x.js'"]);
        let mut s = spec();
        s.on_exit = Some((Word::lit("docker"), vec![Word::lit("stop")]));
        let f = render_launch(&s, "T", Platform::Windows, Some(&pid("C:\\d\\launch-x-rcm-a_pid")));
        pos(&f, &[line, "try {", "  & 'node' 'x.js'", "} finally {"]);
    }

    /// Runs `script` with the real /bin/sh and returns stdout.
    fn sh_out(script: &str, dir: &std::path::Path) -> String {
        let file = dir.join("s.sh");
        std::fs::write(&file, script).unwrap();
        let out = std::process::Command::new("/bin/sh").arg(&file).output().unwrap();
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn field<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines().find_map(|l| l.strip_prefix(key)).unwrap_or_else(|| panic!("{key} missing in {text:?}"))
    }

    #[test]
    fn real_sh_pid_file_names_the_exec_process_and_its_start_time() {
        let dir = std::env::temp_dir().join(format!("rcm-pid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_path = dir.join("launch-x-rcm-a_pid").to_string_lossy().to_string();
        // The program prints its own pid and start time: after `exec` it is the shell's process.
        let mut s = spec();
        s.cwd = Word::lit(&dir.to_string_lossy());
        s.env = vec![];
        s.program = Word::lit("/bin/sh");
        s.args = vec![Word::lit("-c"), Word::lit("echo \"$$\"; LC_ALL=C TZ=UTC0 ps -o lstart= -p \"$$\"")];
        let out = sh_out(&render_launch(&s, "T", Platform::Mac, Some(&pid(&pid_path))), &dir);
        let file = std::fs::read_to_string(&pid_path).unwrap();
        let mut lines = out.lines();
        assert_eq!(field(&file, "pid="), lines.next().unwrap(), "{file}");
        let start = field(&file, "start=");
        assert!(!start.trim().is_empty(), "{file}");
        assert_eq!(start.split_whitespace().collect::<Vec<_>>(), lines.next().unwrap().split_whitespace().collect::<Vec<_>>());
        assert_eq!(field(&file, "nonce="), "n1");
        // The trap form names the wrapper shell: the program's parent.
        s.args = vec![Word::lit("-c"), Word::lit("echo \"$PPID\"")];
        s.on_exit = Some((Word::lit("true"), vec![]));
        let out = sh_out(&render_launch(&s, "T", Platform::Mac, Some(&pid(&pid_path))), &dir);
        let file = std::fs::read_to_string(&pid_path).unwrap();
        assert_eq!(field(&file, "pid="), out.lines().next().unwrap(), "{file}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scripts_of_a_started_run_carry_its_nonce() {
        use crate::runs::{RunPhase, RunRecord, RunState};
        for plat in BOTH {
            let (h, p) = setup();
            set_for_test(plat);
            let mut c = cc("a", "ls");
            c["typeOptions"]["command"] = json!("ls");
            put(&h, vec![c]);
            // No run: no pid file line.
            let list = execution_list(&p);
            let path = list[0].launch.config.args.last().unwrap().clone();
            let read = |path: &str| String::from_utf8(host::fs::read_bytes(path).unwrap()).unwrap();
            assert!(!read(&path).contains("nonce="), "{plat:?}");
            // A run's record carries the nonce: the listing writes the same one (a listing between the
            // start's write and the host's launch must not change it).
            let mut st = RunState::load("/p");
            let mut rec = RunRecord::new("a", "rcm-a", RunPhase::Running);
            rec.launch_nonce = "abc123".into();
            st.upsert(rec);
            st.save();
            execution_list(&p);
            let text = read(&path);
            assert!(text.contains("nonce=abc123"), "{plat:?}: {text}");
            assert!(text.contains(&pid_path("/p", "rcm-a").unwrap()), "{plat:?}: {text}");
            assert!(pid_path("/p", "rcm-a").unwrap().ends_with(&format!("launch-{}-rcm-a_pid", fnv1a64_hex("/p"))));
            assert!(pid_path("/p", "rcm-a.watch").unwrap().ends_with("-rcm-a.watch_pid"));
        }
    }
}
