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
        let (program, mut args) = if p.is_windows() {
            ("powershell", vec![Word::lit("-NoProfile"), Word::lit("-Command")])
        } else {
            ("sh", vec![Word::lit("-c")])
        };
        args.push(line);
        let mut env = Vec::new();
        if cfg.opt_bool("colorOutput") {
            env.push(("FORCE_COLOR".to_string(), Word::lit("1")));
            env.push(("CLICOLOR_FORCE".to_string(), Word::lit("1")));
        }
        Ok(LaunchSpec { cwd, env, path_prepend: vec![], program: Word::lit(program), args, files: vec![], on_exit: None })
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
        LaunchCtx { root: "/ws".into(), workspace_folder_name: "ws".into(), platform: Platform::Mac }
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

    #[test]
    fn the_command_line_reaches_the_shell_verbatim() {
        // Pipes, quotes and globs stay one `sh -c` argument, whatever the configured shell.
        for shell in ["default", "bash", "sh", "zsh"] {
            let line = r#"echo "hello world" && find . -name '*.ts' | grep java"#;
            let s = launch(&cfg(json!({"shell": shell, "command": line})));
            assert_eq!(s.program, Word::lit("sh"));
            assert_eq!(s.args, vec![Word::lit("-c"), Word::lit(line)]);
        }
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
