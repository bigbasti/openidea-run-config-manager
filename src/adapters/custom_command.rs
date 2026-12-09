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

    fn icon(&self) -> &'static str {
        "terminal"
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
