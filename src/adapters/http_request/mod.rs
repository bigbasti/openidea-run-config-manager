//! HTTP Request: the request runs as a `curl` command of the launch script and the response (status
//! line, headers, body: `-i`) is the run's console output. Port of
//! `src/adapters/http-request/HttpRequestAdapter.ts`, `services/buildCurlCommand.ts` and the request
//! building of `services/HttpRequestRunner.ts` ([`curl`]).
//!
//! Secrets: header, body and auth values are arguments of the curl command in the launch script (as
//! env values are exports there); they never reach the plugin log. `${env:X}` references stay
//! references the shell expands.
//! OAuth 2 client credentials: the token request and the request run from a helper script next to
//! the launch script (`sh` on macOS/Linux, `powershell` on Windows), which exports the token for the
//! request.
//! Not ported: the assert script (a stored one stays in run.json untouched, is shown read-only in the
//! form, in the row's tooltip and as a line of the run console) and the response side panel (`responseSink`), the "Execute" button for unsaved forms (run it from
//! the tree), the 2xx flash of the tree row (see `runs::controller`: 4xx and 5xx are shown).

use openidea_plugin::Project;
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::VarCtx;

pub mod curl;

pub struct HttpRequest;

/// Shown in the run console and in the tree when a config carries an `assertScript`.
pub const ASSERT_NOTICE: &str = "Assert scripts aren't run in OpenIDEA yet \u{2014} this request passes on any 2xx.";

fn err(key: &str, message: &str) -> FieldError {
    FieldError { field_key: format!("typeOptions.{key}"), message: message.to_string() }
}

fn vars_of(root: &str, p: Platform) -> VarCtx {
    VarCtx { workspace_folder: root.to_string(), cwd: root.to_string(), platform: p }
}

impl Adapter for HttpRequest {
    fn kind(&self) -> &'static str {
        "http-request"
    }

    fn label(&self) -> &'static str {
        "HTTP Request"
    }

    fn needs_folder_pick(&self) -> bool {
        false
    }

    /// No auto-detection: requests are user-declared.
    fn detect(&self, _project: &Project, _folder: &str) -> Detection {
        Detection {
            defaults: json!({
                "type": "http-request",
                "typeOptions": {
                    "url": "", "method": "GET", "queryParams": [], "headers": [], "bodyKind": "none", "bodyRaw": "",
                    "bodyForm": [], "authKind": "none",
                    "authBasic": {"username": "", "password": ""},
                    "authBearer": {"token": ""},
                    "authApiKey": {"name": "", "value": "", "location": "header"},
                    "authOAuthClientCredentials": {"tokenUrl": "", "clientId": "", "clientSecret": "", "scope": "", "clientAuth": "header"},
                    "timeoutMs": 30000, "followRedirects": true, "verifyTls": true, "assertScript": "", "responseSink": "output"
                }
            }),
            context: json!({}),
            pending: vec![],
        }
    }

    /// The `superRefine` of `HttpRequestTypeOptionsSchema`.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let mut errors = Vec::new();
        if cfg.opt_str("url").trim().is_empty() {
            errors.push(err("url", "URL is required"));
        }
        if cfg.opt_str("method") == "CUSTOM" && cfg.opt_str("customMethod").trim().is_empty() {
            errors.push(err("customMethod", "Custom method is required when method = CUSTOM"));
        }
        if cfg.opt_str("authKind") == "oauth-client-credentials" {
            let oc = |f: &str| cfg.opt("authOAuthClientCredentials").and_then(|o| o.get(f)).and_then(Value::as_str).unwrap_or("").trim().is_empty();
            if oc("tokenUrl") {
                errors.push(err("authOAuthClientCredentials.tokenUrl", "Token endpoint URL is required for OAuth client credentials"));
            }
            if oc("clientId") {
                errors.push(err("authOAuthClientCredentials.clientId", "Client ID is required for OAuth client credentials"));
            }
        }
        errors
    }

    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        if cfg.opt_str("url").trim().is_empty() {
            return Err("the URL is empty".to_string());
        }
        let p = ctx.platform;
        let built = curl::build(cfg, &vars_of(&ctx.root, p), curl::Target::Run);
        let cwd = Word::lit(&ctx.root);
        let curl_program = p.tool("curl");
        let notice = !cfg.opt_str("assertScript").trim().is_empty();
        if built.token.is_none() && !notice {
            return Ok(LaunchSpec { cwd, env: vec![], path_prepend: vec![], program: Word::lit(&curl_program), args: built.request, files: vec![], on_exit: None });
        }
        // A helper script: the OAuth token step and/or the note about the assert script.
        let line = |args: &[Word]| args.iter().map(|a| a.render_arg(p)).collect::<Vec<_>>().join(" ");
        let request_line = line(&built.request);
        let token_line = built.token.as_deref().map(line);
        let w = Word::lit;
        let dir = openidea_plugin::host::fs::plugin_dir().map_err(|e| format!("plugin directory: {e}"))?;
        let sep = if dir.contains('\\') { '\\' } else { '/' };
        let base = format!("{dir}{sep}launch-{}-{}_http", crate::util::hash::fnv1a64_hex(&ctx.root), ctx.ide_id);
        let var = curl::TOKEN_VAR;
        let note = Word::lit(ASSERT_NOTICE).render(p);
        if p.is_windows() {
            let file = format!("{base}.ps1");
            let mut lines = vec!["$PSNativeCommandArgumentPassing = 'Legacy'".to_string()];
            if notice {
                lines.push(format!("Write-Host {note}"));
            }
            if let Some(token_line) = &token_line {
                lines.extend([
                    format!("$resp = (& {curl_program} {token_line} | Out-String)"),
                    "if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }".to_string(),
                    "$tok = $null".to_string(),
                    "try { $tok = ($resp | ConvertFrom-Json).access_token } catch { }".to_string(),
                    "if ([string]::IsNullOrEmpty($tok)) { [Console]::Error.WriteLine('OAuth: the token response has no access_token.'); exit 1 }".to_string(),
                    format!("$env:{var} = $tok"),
                ]);
            }
            lines.extend([
                format!("& {curl_program} {request_line}"),
                "if ($null -eq $LASTEXITCODE) { exit 1 }".to_string(),
                "exit $LASTEXITCODE".to_string(),
            ]);
            let text = lines.join("\r\n") + "\r\n";
            let args = vec![w("-NoProfile"), w("-NonInteractive"), w("-File"), w(&file)];
            Ok(LaunchSpec { cwd, env: vec![], path_prepend: vec![], program: w("powershell"), args, files: vec![(file, text)], on_exit: None })
        } else {
            let file = format!("{base}.sh");
            let mut text = String::from("#!/bin/sh\n");
            if notice {
                text.push_str(&format!("printf '%s\\n' {note}\n"));
            }
            if let Some(token_line) = &token_line {
                text.push_str(&format!(
                    "resp=$({curl_program} {token_line}) || exit $?\n\
                     {var}=$(printf '%s' \"$resp\" | tr -d '\\r\\n' | sed -n 's/.*\"access_token\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p')\n\
                     [ -n \"${var}\" ] || {{ echo 'OAuth: the token response has no access_token.' >&2; exit 1; }}\n\
                     export {var}\n"
                ));
            }
            text.push_str(&format!("exec {curl_program} {request_line}\n"));
            Ok(LaunchSpec { cwd, env: vec![], path_prepend: vec![], program: w("sh"), args: vec![w(&file)], files: vec![(file, text)], on_exit: None })
        }
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

/// `copyCurl` of `EditorPanel.ts`: the command for the current (possibly unsaved) form. The
/// plugin has no clipboard capability, so the page shows it in a read-only box to select and copy.
/// Variable references stay references (`"${API_TOKEN}"`): the command resolves them in the shell
/// it is pasted into, and no secret value is read or sent here.
pub fn copy_curl(cfg: &RunConfig, root: &str, target: &str, p: Platform) -> String {
    let built = curl::build(cfg, &vars_of(root, p), curl::Target::Preview);
    let args = match (target, &built.token) {
        ("token", Some(t)) => t,
        _ => &built.request,
    };
    curl::display(&p.tool("curl"), args, p)
}

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        match cmd {
            "copyCurl" => {
                let mut v = msg.get("config").cloned().unwrap_or(Value::Null);
                if let Value::Object(m) = &mut v {
                    // A form that is not saved yet has no id, and may have no name.
                    for k in ["id", "name"] {
                        if m.get(k).and_then(Value::as_str).is_none_or(str::is_empty) {
                            m.insert(k.into(), json!("unsaved"));
                        }
                    }
                    m.insert("type".into(), json!("http-request"));
                }
                let Ok(cfg) = RunConfig::from_value(v) else {
                    return Some(vec![json!({"cmd": "error", "message": "The form has no values to build a command from."})]);
                };
                let target = msg.get("target").and_then(Value::as_str).unwrap_or("request");
                Some(vec![json!({"cmd": "curlResult", "curl": copy_curl(&cfg, &session.root, target, platform::current())})])
            }
            // The page has no Execute button here; an old page that sends it gets a pointer.
            "executeUnsaved" => Some(vec![json!({"cmd": "error", "message": "Save the configuration, then run it from the tree."})]),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
