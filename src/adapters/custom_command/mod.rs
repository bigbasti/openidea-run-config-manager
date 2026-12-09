//! Custom command: runs the configured line through the platform shell.
//! Port of `src/adapters/custom-command/CustomCommandAdapter.ts` (launch part).

use openidea_plugin::Project;
use serde_json::json;

use super::{Adapter, Detection, FieldError};
use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, VarCtx};

pub struct CustomCommand;

fn valid_env_name(n: &str) -> bool {
    let mut cs = n.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_alphabetic() || c == '_') && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The command line as file text: variable references become the shell's own (`%VAR%` / `$env:VAR`).
fn file_text(line: &Word, ps: bool) -> String {
    line.0
        .iter()
        .map(|s| match s {
            Seg::Lit(l) => l.clone(),
            Seg::Env(n) if !valid_env_name(n) => format!("${{env:{n}}}"),
            Seg::Env(n) if ps => format!("$env:{n}"),
            Seg::Env(n) => format!("%{n}%"),
        })
        .collect()
}

type Invocation = (&'static str, Vec<Word>, Vec<(String, String)>);

/// `typeOptions.shell` (as in `CustomCommandAdapter.buildCommand`): the program, its arguments and
/// the helper files the launch script writes first. Windows `cmd` / `pwsh` take the line from a
/// file in the plugin directory so no quoting layer can alter it.
fn shell_invocation(cfg: &RunConfig, ctx: &LaunchCtx, line: Word) -> Result<Invocation, String> {
    let w = Word::lit;
    let shell = cfg.opt_str("shell");
    if !ctx.platform.is_windows() {
        return Ok(match shell {
            "bash" => ("bash", vec![w("-c"), line], vec![]),
            "zsh" => ("zsh", vec![w("-c"), line], vec![]),
            "pwsh" => ("pwsh", vec![w("-Command"), line], vec![]),
            "cmd" => ("cmd.exe", vec![w("/c"), line], vec![]),
            _ => ("sh", vec![w("-c"), line], vec![]),
        });
    }
    let (ps, program) = match shell {
        "sh" | "bash" | "zsh" => {
            let program = match shell { "sh" => "sh", "bash" => "bash", _ => "zsh" };
            return Ok((program, vec![w("-c"), line], vec![]));
        }
        "pwsh" => (true, "pwsh"),
        "powershell" => (true, "powershell"),
        _ => (false, "cmd.exe"),
    };
    let dir = openidea_plugin::host::fs::plugin_dir().map_err(|e| format!("plugin directory: {e}"))?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let base = format!("{dir}{sep}launch-{}-{}_line", crate::util::hash::fnv1a64_hex(&ctx.root), ctx.ide_id);
    let text = file_text(&line, ps);
    if ps {
        let file = format!("{base}.ps1");
        let args = vec![w("-NoProfile"), w("-NonInteractive"), w("-File"), w(&file)];
        Ok((program, args, vec![(file, format!("{text}\r\n"))]))
    } else {
        let file = format!("{base}.cmd");
        let args = vec![w("/d"), w("/c"), w(&file)];
        Ok((program, args, vec![(file, format!("@chcp 65001 >nul\r\n@echo off\r\n{text}\r\n"))]))
    }
}

impl Adapter for CustomCommand {
    fn kind(&self) -> &'static str {
        "custom-command"
    }

    fn label(&self) -> &'static str {
        "Custom Command"
    }

    fn needs_folder_pick(&self) -> bool {
        false
    }

    fn detect(&self, _project: &Project, _folder: &str) -> Detection {
        Detection {
            defaults: json!({
                "type": "custom-command",
                "typeOptions": {"command": "", "cwd": "", "shell": "default", "interactive": false, "colorOutput": true}
            }),
            context: json!({}),
            pending: vec![],
        }
    }

    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        if cfg.opt_str("command").trim().is_empty() {
            vec![FieldError { field_key: "typeOptions.command".into(), message: "Command is required".into() }]
        } else {
            vec![]
        }
    }

    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let line = cfg.opt_str("command");
        if line.trim().is_empty() {
            return Err("custom command is empty".to_string());
        }
        let p = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };
        let cwd = match cfg.opt_str("cwd").trim() {
            "" => Word::lit(&project_dir),
            c => {
                let w = resolve(c, &vars);
                // Relative paths resolve against the workspace folder; absolute or variable-led ones pass through.
                let absolute = match w.0.first() {
                    Some(Seg::Lit(l)) => l.starts_with('/') || l.starts_with('\\') || l.as_bytes().get(1) == Some(&b':'),
                    Some(Seg::Env(_)) => true,
                    None => true,
                };
                if absolute {
                    w
                } else {
                    let mut segs = vec![Seg::Lit(p.join(&ctx.root, ""))];
                    segs.push(Seg::Lit(if p.is_windows() { "\\".into() } else { "/".into() }));
                    segs.extend(w.0);
                    Word(segs)
                }
            }
        };
        let line = resolve(line, &vars);
        let (program, args, files) = shell_invocation(cfg, ctx, line)?;
        let mut env = Vec::new();
        if cfg.opt_bool("colorOutput") {
            env.push(("FORCE_COLOR".to_string(), Word::lit("1")));
            env.push(("CLICOLOR_FORCE".to_string(), Word::lit("1")));
        }
        Ok(LaunchSpec { cwd, env, path_prepend: vec![], program: Word::lit(program), args, files, on_exit: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::platform::Platform;
    use openidea_plugin::mock::MockHost;
    use serde_json::{json, Value};

    fn cfg(type_options: Value) -> RunConfig {
        let mut to = json!({"command": "echo hello", "cwd": "", "shell": "bash", "interactive": false});
        for (k, v) in type_options.as_object().unwrap() {
            to[k] = v.clone();
        }
        RunConfig::from_value(json!({
            "id": "gggggggg-1111-2222-3333-444444444444", "name": "x", "type": "custom-command",
            "projectPath": "", "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "",
            "typeOptions": to
        }))
        .unwrap()
    }

    fn ctx() -> LaunchCtx {
        LaunchCtx { ide_id: "rcm-x".into(), root: "/ws".into(), workspace_folder_name: "ws".into(), platform: Platform::Mac }
    }

    fn launch(c: &RunConfig) -> LaunchSpec {
        CustomCommand.launch(c, &ctx()).unwrap()
    }

    #[test]
    fn detect_matches_any_folder() {
        let host = MockHost::install();
        let project = host.invocation().project().unwrap();
        let d = CustomCommand.detect(&project, "/anywhere");
        assert_eq!(d.defaults["type"], "custom-command");
        assert_eq!(d.defaults["typeOptions"]["shell"], "default");
        assert_eq!(d.context, json!({}));
        assert!(d.pending.is_empty());
    }

    #[test]
    fn needs_no_folder_pick() {
        assert!(!CustomCommand.needs_folder_pick());
    }

    #[test]
    fn custom_command_context_golden() {
        let host = MockHost::install();
        let project = host.invocation().project().unwrap();
        let ctx = CustomCommand.detect(&project, "/ws").context;
        let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/custom-command.context.json");
        if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
            std::fs::write(path, &text).unwrap();
        }
        assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
    }

    #[test]
    fn validate_requires_a_command() {
        let errs = CustomCommand.validate(&cfg(json!({"command": "  "})));
        assert_eq!(errs, vec![FieldError { field_key: "typeOptions.command".into(), message: "Command is required".into() }]);
        assert!(CustomCommand.validate(&cfg(json!({}))).is_empty());
    }

    fn ctx_for(p: Platform) -> LaunchCtx {
        let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
        LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
    }

    fn shell_launch(shell: &str, line: &str, p: Platform) -> LaunchSpec {
        let c = cfg(json!({"shell": shell, "command": line}));
        CustomCommand.launch(&c, &ctx_for(p)).unwrap()
    }

    fn words(ws: &[&str]) -> Vec<Word> {
        ws.iter().map(|w| Word::lit(w)).collect()
    }

    const LINE: &str = r#"echo "hello world" && find . -name '*.ts' | grep java"#;

    #[test]
    fn unix_shells() {
        let _host = MockHost::install();
        for (shell, program, flag) in [
            ("default", "sh", "-c"),
            ("sh", "sh", "-c"),
            ("bash", "bash", "-c"),
            ("zsh", "zsh", "-c"),
            ("pwsh", "pwsh", "-Command"),
            ("cmd", "cmd.exe", "/c"),
        ] {
            for p in [Platform::Mac, Platform::Linux] {
                let s = shell_launch(shell, LINE, p);
                assert_eq!(s.program, Word::lit(program), "{shell}");
                assert_eq!(s.args, vec![Word::lit(flag), Word::lit(LINE)], "{shell}");
                assert!(s.files.is_empty());
            }
        }
    }

    fn plugin_file(ext: &str) -> String {
        let dir = openidea_plugin::host::fs::plugin_dir().unwrap();
        let sep = if dir.contains('\\') { '\\' } else { '/' };
        format!("{dir}{sep}launch-{}-rcm-x_line{ext}", crate::util::hash::fnv1a64_hex("C:\\ws"))
    }

    #[test]
    fn windows_default_and_cmd_run_a_cmd_file() {
        let _host = MockHost::install();
        for shell in ["default", "cmd"] {
            let s = shell_launch(shell, "dir & echo %FOO%", Platform::Windows);
            let file = plugin_file(".cmd");
            assert_eq!(s.program, Word::lit("cmd.exe"));
            assert_eq!(s.args, vec![Word::lit("/d"), Word::lit("/c"), Word::lit(&file)]);
            assert_eq!(s.files, vec![(file, "@chcp 65001 >nul\r\n@echo off\r\ndir & echo %FOO%\r\n".to_string())]);
        }
    }

    #[test]
    fn windows_pwsh_and_powershell_run_a_ps1_file() {
        let _host = MockHost::install();
        for shell in ["pwsh", "powershell"] {
            let s = shell_launch(shell, "Get-ChildItem | Select-Object -First 5", Platform::Windows);
            let file = plugin_file(".ps1");
            assert_eq!(s.program, Word::lit(shell));
            assert_eq!(s.args, words(&["-NoProfile", "-NonInteractive", "-File"]).into_iter().chain([Word::lit(&file)]).collect::<Vec<_>>());
            assert_eq!(s.files, vec![(file, "Get-ChildItem | Select-Object -First 5\r\n".to_string())]);
        }
    }

    #[test]
    fn windows_unix_shells_are_native_arguments() {
        let _host = MockHost::install();
        for shell in ["sh", "bash", "zsh"] {
            let s = shell_launch(shell, LINE, Platform::Windows);
            assert_eq!(s.program, Word::lit(shell));
            assert_eq!(s.args, vec![Word::lit("-c"), Word::lit(LINE)]);
            assert!(s.files.is_empty());
        }
    }

    #[test]
    fn windows_file_content_keeps_variables_live() {
        let _host = MockHost::install();
        let c = cfg(json!({"shell": "cmd", "command": "echo ${env:FOO}!"}));
        let s = CustomCommand.launch(&c, &ctx_for(Platform::Windows)).unwrap();
        assert_eq!(s.files[0].1, "@chcp 65001 >nul\r\n@echo off\r\necho %FOO%!\r\n");
        let c = cfg(json!({"shell": "pwsh", "command": "echo ${env:FOO}!"}));
        let s = CustomCommand.launch(&c, &ctx_for(Platform::Windows)).unwrap();
        assert_eq!(s.files[0].1, "echo $env:FOO!\r\n");
    }

    #[test]
    fn colliding_and_overlapping_ids_get_distinct_helper_files() {
        let _host = MockHost::install();
        let mk = |id: &str, line: &str, shell: &str| {
            RunConfig::from_value(json!({
                "id": id, "name": "n", "type": "custom-command", "projectPath": "", "workspaceFolder": "",
                "env": {}, "programArgs": "", "vmArgs": "",
                "typeOptions": {"command": line, "cwd": "", "shell": shell, "interactive": false}
            }))
            .unwrap()
        };
        // A_1 and a-1 sanitize to the same id; x (pwsh helper) vs a config whose id is x-line.
        let cfgs = [mk("A_1", "echo one", "cmd"), mk("a-1", "echo two", "cmd"), mk("x", "echo px", "pwsh"), mk("x-line", "echo xl", "cmd")];
        let ids = crate::launch::ids::ide_ids(&cfgs);
        let mut seen = std::collections::HashSet::new();
        for (c, (_, ide)) in cfgs.iter().zip(&ids) {
            let ctx = LaunchCtx { ide_id: ide.clone(), ..ctx_for(Platform::Windows) };
            let s = CustomCommand.launch(c, &ctx).unwrap();
            let (path, text) = &s.files[0];
            assert!(seen.insert(path.clone()), "duplicate helper {path}");
            let main = crate::launch::scripts::script_path(&ctx.root, ide, Platform::Windows).unwrap();
            assert_ne!(path, &main);
            let line = match c.id() { "A_1" => "echo one", "a-1" => "echo two", "x" => "echo px", _ => "echo xl" };
            assert!(text.contains(line), "{path}: {text}");
        }
        assert_eq!(seen.len(), 4);
    }

    #[test]
    fn helper_encodings() {
        let _host = MockHost::install();
        let s = shell_launch("pwsh", "echo \u{e4}", Platform::Windows);
        let script = crate::launch::render_script(&s, "t", Platform::Windows);
        assert!(script.contains("UTF8Encoding $true"), "{script}");
        let s = shell_launch("cmd", "echo \u{e4}", Platform::Windows);
        assert!(s.files[0].1.starts_with("@chcp 65001 >nul\r\n"));
        let script = crate::launch::render_script(&s, "t", Platform::Windows);
        assert!(script.contains("UTF8Encoding $false"));
    }

    /// Runs the rendered launch script of `shell` with the real /bin/sh; `None` when `shell` is missing.
    fn run_for_real(shell: &str, line: &str) -> Option<String> {
        let probe = std::process::Command::new(shell).arg("-c").arg("true").status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("SKIPPED: {shell} is not installed");
            return None;
        }
        let dir = std::env::temp_dir().join(format!("rcm-cc-{shell}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: dir.to_string_lossy().into(), workspace_folder_name: "w".into(), platform: Platform::Mac };
        let spec = CustomCommand.launch(&cfg(json!({"shell": shell, "command": line})), &ctx).unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, crate::launch::render_script(&spec, "t", Platform::Mac)).unwrap();
        let out = std::process::Command::new("/bin/sh").arg(&script).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    #[test]
    fn bash_and_zsh_really_interpret_the_line() {
        let _host = MockHost::install();
        if let Some(out) = run_for_real("bash", r#"[[ -n x ]] && echo "bash:${BASH_VERSION:+yes}""#) {
            assert_eq!(out, "bash:yes");
        }
        if let Some(out) = run_for_real("zsh", r#"echo "zsh:${ZSH_VERSION:+yes}""#) {
            assert_eq!(out, "zsh:yes");
        }
        assert_eq!(run_for_real("sh", "echo hi | tr a-z A-Z").unwrap(), "HI");
    }

    #[test]
    fn color_output_sets_force_color() {
        let s = launch(&cfg(json!({"colorOutput": true})));
        assert_eq!(
            s.env,
            vec![("FORCE_COLOR".to_string(), Word::lit("1")), ("CLICOLOR_FORCE".to_string(), Word::lit("1"))]
        );
        assert!(launch(&cfg(json!({}))).env.is_empty());
    }

    #[test]
    fn cwd_override() {
        assert_eq!(launch(&cfg(json!({"cwd": "tools/scripts"}))).cwd.render(Platform::Mac), "'/ws/tools/scripts'");
        assert_eq!(launch(&cfg(json!({"cwd": "/opt/custom"}))).cwd.render(Platform::Mac), "'/opt/custom'");
        assert_eq!(launch(&cfg(json!({}))).cwd.render(Platform::Mac), "'/ws'");
    }

    #[test]
    fn empty_command_does_not_launch() {
        assert!(CustomCommand.launch(&cfg(json!({"command": " "})), &ctx()).is_err());
    }
}
