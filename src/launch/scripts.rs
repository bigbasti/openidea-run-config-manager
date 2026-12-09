//! Script files in the plugin directory and the IDE execution configuration list.

use openidea_plugin::{
    Error, OutputMode, PluginExecutionConfiguration, PluginLaunchConfiguration, PluginRunConfiguration, Project,
    host,
};

use super::{LaunchCtx, LaunchSpec, render_script};
use crate::adapters;
use crate::caps;
use crate::envfile::parse_dotenv;
use crate::launch::ids;
use crate::model::RunConfig;
use crate::store::{ConfigStore, Loaded};
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::{VarCtx, resolve};

const MAX_NAME: usize = 128;
const MAX_IDE_ID: usize = 64;

fn log(level: openidea_plugin::LogLevel, msg: &str) {
    host::log(level, msg);
}

/// `<plugin_dir>/launch/<fnv1a64 of root>/<ide_id>.<sh|ps1>`.
pub fn script_path(root: &str, ide_id: &str, p: Platform) -> Result<String, Error> {
    let dir = host::fs::plugin_dir()?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    Ok(format!("{dir}{sep}launch{sep}{}{sep}{ide_id}.{}", fnv1a64_hex(root), p.script_ext()))
}

fn flat_script_path(root: &str, ide_id: &str, p: Platform) -> Result<String, Error> {
    let dir = host::fs::plugin_dir()?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    Ok(format!("{dir}{sep}launch-{}-{ide_id}.{}", fnv1a64_hex(root), p.script_ext()))
}

fn project_for(root: &str) -> Option<Project> {
    host::projects().ok()?.into_iter().find(|p| p.root().is_ok_and(|r| r == root))
}

/// Env files in order, then the config's `env`, then the adapter's. Later wins in the shell.
pub fn env_for(cfg: &RunConfig, project: &Project, spec_env: Vec<(String, Word)>) -> Vec<(String, Word)> {
    let p = platform::current();
    let root = project.root().unwrap_or_default();
    let vars = VarCtx { workspace_folder: root.clone(), cwd: p.join(&root, cfg.project_path()), platform: p };
    let mut out = Vec::new();
    for file in cfg.env_files() {
        let resolved = resolve(&file, &vars).render(Platform::Linux);
        let rel = resolved.trim_matches('\'').to_string();
        let rel = match rel.strip_prefix(&format!("{root}/")).or_else(|| rel.strip_prefix(&format!("{root}\\"))) {
            Some(r) => r.to_string(),
            None if rel.starts_with('/') || rel.as_bytes().get(1) == Some(&b':') => rel,
            None => p.join(cfg.project_path(), &rel).replace('\\', "/"),
        };
        match project.read_file(&rel) {
            Ok(text) => out.extend(parse_dotenv(&text).into_iter().map(|(k, v)| (k, resolve(&v, &vars)))),
            Err(e) => log(openidea_plugin::LogLevel::Warn, &format!("env file {file} skipped: {e}")),
        }
    }
    out.extend(cfg.env().into_iter().map(|(k, v)| (k, resolve(&v, &vars))));
    out.extend(spec_env);
    out
}

fn write_with(project: &Project, cfg: &RunConfig, ide_id: &str, ctx: &LaunchCtx, watch: bool) -> Result<String, String> {
    let adapter = adapters::adapter(cfg.kind()).ok_or_else(|| format!("no adapter for type {}", cfg.kind()))?;
    let spec = if watch {
        adapter.watch_launch(cfg, ctx).ok_or_else(|| "no watch launch".to_string())?
    } else {
        adapter.launch(cfg, ctx)?
    };
    let spec = LaunchSpec { env: env_for(cfg, project, spec.env.clone()), ..spec };
    let dir = host::fs::plugin_dir().map_err(|e| e.to_string())?;
    for (path, content) in &spec.files {
        if !path.starts_with(&dir) {
            return Err(format!("{path} is outside the plugin directory"));
        }
        host::fs::write_file(path, content).map_err(|e| format!("{path}: {e}"))?;
    }
    let id = if watch { format!("{ide_id}.watch") } else { ide_id.to_string() };
    let text = render_script(&spec, cfg.name(), ctx.platform);
    let write = |path: &str| {
        if ctx.platform.is_windows() {
            host::fs::write_bytes(path, text.as_bytes())
        } else {
            host::fs::write_file(path, &text)
        }
    };
    let path = script_path(&ctx.root, &id, ctx.platform).map_err(|e| e.to_string())?;
    // The SDK cannot create directories: when `launch/<hash>/` does not exist, the script goes
    // directly into the plugin directory instead.
    let path = match write(&path) {
        Ok(()) => path,
        Err(first) => {
            let flat = flat_script_path(&ctx.root, &id, ctx.platform).map_err(|e| e.to_string())?;
            write(&flat).map_err(|e| format!("{path}: {first}; {flat}: {e}"))?;
            flat
        }
    };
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

fn entry(id: &str, name: String, path: &str, p: Platform) -> PluginExecutionConfiguration {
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
            debugger: None,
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
    let ctx = LaunchCtx {
        workspace_folder_name: root.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string(),
        root,
        platform: p,
    };
    let mut out = Vec::new();
    for (cfg, (_, ide_id)) in configs.iter().zip(ids::ide_ids(&configs)) {
        match write_with(project, cfg, &ide_id, &ctx, false) {
            Ok(path) => out.push(entry(&ide_id, ide_name(cfg.name(), ""), &path, p)),
            Err(e) => {
                log(openidea_plugin::LogLevel::Warn, &format!("configuration {} not launchable: {e}", cfg.id()));
                continue;
            }
        }
        let watch_id = format!("{ide_id}.watch");
        let has_watch = adapters::adapter(cfg.kind()).is_some_and(|a| a.watch_launch(cfg, &ctx).is_some());
        if has_watch && watch_id.len() <= MAX_IDE_ID {
            match write_with(project, cfg, &ide_id, &ctx, true) {
                Ok(path) => out.push(entry(&watch_id, ide_name(cfg.name(), " (watch)"), &path, p)),
                Err(e) => log(openidea_plugin::LogLevel::Warn, &format!("watch of {} skipped: {e}", cfg.id())),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::platform::set_for_test;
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
        pos(&u, &["'node' 'x.js' & child=$!", "trap 'kill \"$child\" 2>/dev/null; '\\''docker'\\'' '\\''stop'\\'' '\\''a b'\\''' TERM INT HUP", "wait \"$child\"; status=$?", "'docker' 'stop' 'a b'", "exit $status"]);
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
    fn nested_directory_is_used_when_it_exists() {
        let (h, p) = setup();
        put(&h, vec![cc("a", "ls")]);
        set_for_test(Platform::Mac);
        h.add_external_file(&format!("{}/launch/{}/keep", host::fs::plugin_dir().unwrap(), fnv1a64_hex("/p")), "");
        let path = execution_list(&p)[0].launch.config.args[0].clone();
        assert_eq!(path, script_path("/p", "rcm-a", Platform::Mac).unwrap());
    }

    #[test]
    fn flat_fallback_without_directory() {
        let (h, p) = setup();
        put(&h, vec![cc("a", "ls")]);
        set_for_test(Platform::Mac);
        let path = execution_list(&p)[0].launch.config.args[0].clone();
        assert_eq!(path, format!("{}/launch-{}-rcm-a.sh", host::fs::plugin_dir().unwrap(), fnv1a64_hex("/p")));
    }

    #[test]
    fn script_paths_live_in_plugin_dir() {
        let (_h, _p) = setup();
        let path = script_path("/p", "rcm-a", Platform::Mac).unwrap();
        let dir = host::fs::plugin_dir().unwrap();
        assert!(path.starts_with(&dir));
        assert!(path.contains(&format!("/launch/{}/", fnv1a64_hex("/p"))));
        assert!(path.ends_with("/rcm-a.sh"));
        assert!(script_path("/p", "rcm-a", Platform::Windows).unwrap().ends_with("/rcm-a.ps1"));
    }

    #[test]
    fn env_files_then_config_env_then_adapter_env() {
        let (h, p) = setup();
        h.add_file("a.env", "A=1\nB=1\n");
        let mut c = cc("a", "env");
        c["envFiles"] = json!(["a.env", "missing.env"]);
        c["env"] = json!({"B": "2", "H": "${userHome}"});
        put(&h, vec![c]);
        let cfg = RunConfig::from_value(serde_json::from_str::<serde_json::Value>(&p.read_file(".vscode/run.json").unwrap()).unwrap()["configurations"][0].clone()).unwrap();
        set_for_test(Platform::Mac);
        let env = env_for(&cfg, &p, vec![("Z".into(), Word::lit("z"))]);
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["A", "B", "B", "H", "Z"]);
        assert_eq!(env[3].1, Word(vec![crate::util::shell::Seg::Env("HOME".into())]));
    }
}
