//! HTTP Request: the request runs as a `curl` command of the launch script and the response (status
//! line, headers, body: `-i`) is the run's console output. Port of
//! `src/adapters/http-request/HttpRequestAdapter.ts`, `services/buildCurlCommand.ts` and the request
//! building of `services/HttpRequestRunner.ts` ([`curl`]).
//!
//! Secrets: headers and auth values (and a URL with an API key) are written by a helper script to a
//! curl config file next to it (mode 0600, removed when curl is done) and passed with `-K`, so
//! they are never arguments of curl that other local users could read from the process list
//! ([`curl`]). The helper script itself, like every launch script, holds them in the plugin
//! directory (owner-only). Bodies stay arguments. Nothing reaches the plugin log. `${env:X}`
//! references stay references the shell expands.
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
use crate::util::shell::{command_line, Seg, Word};
use crate::vars::VarCtx;

pub mod curl;
pub mod dialog;
pub mod placeholders;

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
                    "timeoutMs": 30000, "followRedirects": true, "verifyTls": true, "assertScript": "", "responseSink": "output",
                    "proxyMode": "system", "proxyUrl": "", "proxyBypass": ""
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
        if cfg.opt_str("proxyMode") == "custom" && cfg.opt_str("proxyUrl").trim().is_empty() {
            errors.push(err("proxyUrl", "Proxy URL is required when the proxy is set to a custom one"));
        }
        errors
    }

    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        if cfg.opt_str("url").trim().is_empty() {
            return Err("the URL is empty".to_string());
        }
        let cfg = &placeholders::resolved(&ctx.root, cfg);
        let p = ctx.platform;
        let built = curl::build(cfg, &vars_of(&ctx.root, p), curl::Target::Run);
        let cwd = Word::lit(&ctx.root);
        let curl_program = p.tool("curl");
        let notice = !cfg.opt_str("assertScript").trim().is_empty();
        let secrets = !built.request_config.is_empty() || !built.token_config.is_empty();
        if built.token.is_none() && !notice && !secrets {
            return Ok(LaunchSpec { cwd, env: vec![], path_prepend: vec![], program: Word::lit(&curl_program), args: built.request, files: vec![], on_exit: None });
        }
        // A helper script: the curl config file of the secrets, the OAuth token step and/or the
        // note about the assert script.
        // `curl [-K <config file>] args…`, quoted like every command line of a script.
        let line = |args: &[Word], config: &[(&'static str, Word)]| {
            let mut all = if config.is_empty() { Vec::new() } else { vec![Word::lit("-K"), Word(vec![Seg::Env(CONFIG_VAR.into())])] };
            all.extend(args.iter().cloned());
            command_line(p, &Word::lit(&curl_program), &all)
        };
        let request_line = line(&built.request, &built.request_config);
        let token_line = built.token.as_deref().map(|t| line(t, &built.token_config));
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
            if secrets {
                lines.extend(ps_config_prelude());
            }
            lines.push("$code = 1".to_string());
            lines.push("try {".to_string());
            if let Some(token_line) = &token_line {
                lines.extend(ps_write_config(&built.token_config));
                lines.extend([
                    format!("$resp = ({token_line} | Out-String)"),
                    "if ($LASTEXITCODE -ne 0) { $code = $LASTEXITCODE } else {".to_string(),
                    "$tok = $null".to_string(),
                    "try { $tok = ($resp | ConvertFrom-Json).access_token } catch { }".to_string(),
                    "if ([string]::IsNullOrEmpty($tok)) { [Console]::Error.WriteLine('OAuth: the token response has no access_token.'); $code = 1 } else {".to_string(),
                    format!("$env:{var} = $tok"),
                ]);
            }
            lines.extend(ps_write_config(&built.request_config));
            lines.extend([request_line.clone(), "$code = $LASTEXITCODE".to_string()]);
            if token_line.is_some() {
                lines.extend(["}".to_string(), "}".to_string()]);
            }
            lines.extend([
                "} finally {".to_string(),
                format!("if ($env:{CONFIG_VAR}) {{ Remove-Item -LiteralPath $env:{CONFIG_VAR} -Force -ErrorAction SilentlyContinue }}"),
                "}".to_string(),
                "if ($null -eq $code) { exit 1 }".to_string(),
                "exit $code".to_string(),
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
            if secrets {
                text.push_str(SH_CONFIG_PRELUDE);
            }
            if let Some(token_line) = &token_line {
                text.push_str(&sh_write_config(&built.token_config));
                text.push_str(&format!(
                    "resp=$({token_line}) || exit $?\n\
                     {var}=$(printf '%s' \"$resp\" | tr -d '\\r\\n' | sed -n 's/.*\"access_token\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p')\n\
                     [ -n \"${var}\" ] || {{ echo 'OAuth: the token response has no access_token.' >&2; exit 1; }}\n\
                     export {var}\n"
                ));
            }
            if secrets {
                // Not `exec`: the shell stays to remove the config file when curl is done.
                text.push_str(&sh_write_config(&built.request_config));
                text.push_str(&format!("{request_line}\nexit $?\n"));
            } else {
                text.push_str(&format!("exec {request_line}\n"));
            }
            Ok(LaunchSpec { cwd, env: vec![], path_prepend: vec![], program: w("sh"), args: vec![w(&file)], files: vec![(file, text)], on_exit: None })
        }
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

// ---- the curl config file of a run's secrets ----

/// The helper's variable with the path of the curl config file (passed to curl as `-K`).
const CONFIG_VAR: &str = "RCM_CURL_CFG";

/// sh: the config file lives next to the helper (`<plugin_dir>/launch-…_http.cfg`, a directory
/// only the user can open), is created with mode 0600 (`umask 077`) and removed when the helper
/// ends, however it ends (EXIT, and INT/TERM turned into exits). Values are written with
/// `printf '%s'` (never as an argument of curl) and quoted for curl's config syntax: `\` and `"`
/// escaped, CR/LF dropped (they would start a new option).
const SH_CONFIG_PRELUDE: &str = "umask 077\n\
RCM_CURL_CFG=\"${0%.sh}.cfg\"\n\
trap 'rm -f \"$RCM_CURL_CFG\"' EXIT\n\
trap 'exit 130' INT\n\
trap 'exit 143' TERM\n\
rcm_cq() { printf '%s' \"$1\" | tr -d '\\r\\n' | sed -e 's/\\\\/\\\\\\\\/g' -e 's/\"/\\\\\"/g'; }\n";

/// sh: (re)writes the config file with `entries` (empty: nothing written).
fn sh_write_config(entries: &[(&'static str, Word)]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let p = Platform::Mac;
    let mut out = String::from("{\n");
    for (option, value) in entries {
        out.push_str(&format!("printf '%s = \"%s\"\\n' {option} \"$(rcm_cq {})\"\n", value.render(p)));
    }
    out.push_str("} > \"$RCM_CURL_CFG\" || exit 1\n");
    out
}

/// PowerShell: the config file next to the helper (`.cfg` for `.ps1`) in the plugin directory
/// (owner-only ACL), removed in `finally`; values quoted for curl like on sh.
fn ps_config_prelude() -> Vec<String> {
    vec![
        "$env:RCM_CURL_CFG = [IO.Path]::ChangeExtension($PSCommandPath, '.cfg')".to_string(),
        "function RcmCq([string]$v) { (($v -replace \"[`r`n]\", '') -replace '\\\\', '\\\\') -replace '\"', '\\\"' }".to_string(),
    ]
}

/// PowerShell: (re)writes the config file with `entries` (UTF-8 without BOM).
fn ps_write_config(entries: &[(&'static str, Word)]) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    let p = Platform::Windows;
    let lines: Vec<String> = entries.iter().map(|(option, value)| format!("('{option} = \"' + (RcmCq {}) + '\"')", value.render(p))).collect();
    vec![format!("[IO.File]::WriteAllLines($env:RCM_CURL_CFG, [string[]]@({}))", lines.join(", "))]
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

/// `copyCurl` of `EditorPanel.ts`: the command for the current (possibly unsaved) form. The
/// plugin has no clipboard capability, so the page shows it in a read-only box to select and copy.
/// Variable references stay references (`"${API_TOKEN}"`): the command resolves them in the shell
/// it is pasted into, and no secret value is read or sent here.
pub fn copy_curl(cfg: &RunConfig, root: &str, target: &str, p: Platform) -> String {
    let cfg = &placeholders::resolved(root, cfg);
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
