use super::*;
use openidea_plugin::mock::MockHost;

fn base() -> Value {
    json!({
        "url": "https://example.com/api", "method": "GET", "customMethod": "", "queryParams": [], "headers": [],
        "bodyKind": "none", "bodyRaw": "", "bodyForm": [], "authKind": "none",
        "authBasic": {"username": "", "password": ""}, "authBearer": {"token": ""},
        "authApiKey": {"name": "", "value": "", "location": "header"},
        "authOAuthClientCredentials": {"tokenUrl": "https://auth.example.com/token", "clientId": "my-client", "clientSecret": "my-secret", "scope": "", "clientAuth": "header"},
        "timeoutMs": 30000, "followRedirects": true, "verifyTls": true, "assertScript": "", "responseSink": "output"
    })
}

fn cfg(over: Value) -> RunConfig {
    let mut to = base();
    for (k, v) in over.as_object().unwrap() {
        to[k] = v.clone();
    }
    RunConfig::from_value(json!({
        "id": "hhhhhhhh-1111-2222-3333-444444444444", "name": "x", "type": "http-request", "projectPath": "", "workspaceFolder": "",
        "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to
    }))
    .unwrap()
}

fn row(k: &str, v: &str, enabled: bool) -> Value {
    json!({"key": k, "value": v, "enabled": enabled})
}

fn preview(over: Value) -> String {
    copy_curl(&cfg(over), "/ws", "request", Platform::Mac)
}

fn token_preview(over: Value) -> String {
    copy_curl(&cfg(over), "/ws", "token", Platform::Mac)
}

fn oauth(over: Value) -> Value {
    let mut o = base()["authOAuthClientCredentials"].clone();
    for (k, v) in over.as_object().unwrap() {
        o[k] = v.clone();
    }
    json!({"authKind": "oauth-client-credentials", "authOAuthClientCredentials": o})
}

fn b64(s: &str) -> String {
    curl::base64(s.as_bytes())
}

// ---- buildRequestCurl.test.ts ----

#[test]
fn get_omits_x_flag() {
    let c = preview(json!({}));
    assert!(!c.contains("-X"), "{c}");
    assert!(c.contains("https://example.com/api"));
    assert!(c.starts_with("curl "));
}

#[test]
fn post_and_custom_methods() {
    assert!(preview(json!({"method": "POST"})).contains("-X POST"));
    assert!(preview(json!({"method": "CUSTOM", "customMethod": "PURGE"})).contains("-X PURGE"));
    let blank = preview(json!({"method": "CUSTOM", "customMethod": ""}));
    assert!(!blank.contains("-X") && !blank.contains('#'), "{blank}");
}

#[test]
fn head_uses_dash_i_not_a_verb_that_waits_for_a_body() {
    let c = preview(json!({"method": "HEAD"}));
    assert!(c.contains(" -I ") && !c.contains("-X"), "{c}");
}

#[test]
fn get_with_a_body_keeps_the_verb() {
    let c = preview(json!({"bodyKind": "raw", "bodyRaw": "x"}));
    assert!(c.contains("-X GET"), "{c}");
}

#[test]
fn enabled_query_params_are_appended_encoded() {
    let c = preview(json!({"queryParams": [row("foo", "bar", true), row("skip", "me", false), row("a b", "c&d", true)]}));
    assert!(c.contains("'https://example.com/api?foo=bar&a%20b=c%26d'"), "{c}");
    assert!(!c.contains("skip=me"));
    let c = preview(json!({"url": "https://example.com/x?q=1", "queryParams": [row("foo", "bar", true)]}));
    assert!(c.contains("'https://example.com/x?q=1&foo=bar'"), "{c}");
}

#[test]
fn enabled_user_headers() {
    let c = preview(json!({"headers": [row("X-Custom", "hello", true), row("X-Skip", "bye", false)]}));
    assert!(c.contains("-H 'X-Custom: hello'"));
    assert!(!c.contains("X-Skip"));
}

#[test]
fn basic_auth() {
    let c = preview(json!({"authKind": "basic", "authBasic": {"username": "user", "password": "pass"}}));
    assert!(c.contains(&format!("-H 'Authorization: Basic {}'", b64("user:pass"))), "{c}");
    assert_eq!(b64("user:pass"), "dXNlcjpwYXNz");
    assert_eq!(b64("ab"), "YWI=");
    assert_eq!(b64("a"), "YQ==");
}

#[test]
fn basic_auth_from_variables_is_left_to_curl() {
    let c = preview(json!({"authKind": "basic", "authBasic": {"username": "u", "password": "${env:PW}"}}));
    assert!(c.contains("--basic -u 'u'\":\"\"${PW}\"") || c.contains("--basic -u 'u:'\"${PW}\""), "{c}");
    assert!(!c.contains("Authorization"));
}

#[test]
fn bearer_and_api_key() {
    assert!(preview(json!({"authKind": "bearer", "authBearer": {"token": "mytoken"}})).contains("-H 'Authorization: Bearer mytoken'"));
    let header = preview(json!({"authKind": "apiKey", "authApiKey": {"name": "X-Api-Key", "value": "secret", "location": "header"}}));
    assert!(header.contains("-H 'X-Api-Key: secret'"));
    let query = preview(json!({"authKind": "apiKey", "authApiKey": {"name": "api_key", "value": "secret", "location": "query"}}));
    assert!(query.contains("api_key=secret") && !query.contains("-H 'api_key:"), "{query}");
}

#[test]
fn oauth_uses_the_placeholder_in_the_preview() {
    let c = preview(oauth(json!({})));
    assert!(c.contains("Authorization: Bearer <access_token>"));
    assert!(!c.contains('#'));
}

#[test]
fn body_kinds() {
    let c = preview(json!({"method": "POST", "bodyKind": "json", "bodyRaw": "{\"a\":1}"}));
    assert!(c.contains("--data-raw '{\"a\":1}'") && c.contains("Content-Type: application/json"), "{c}");
    let c = preview(json!({"method": "POST", "bodyKind": "form-urlencoded", "bodyForm": [row("a", "1", true), row("b", "2", false)]}));
    assert!(c.contains("--data-urlencode 'a=1'") && !c.contains("b=2"), "{c}");
    assert!(c.contains("Content-Type: application/x-www-form-urlencoded"));
    let c = preview(json!({"method": "POST", "bodyKind": "raw", "bodyRaw": "hello world"}));
    assert!(c.contains("--data-raw 'hello world'") && c.contains("Content-Type: text/plain"), "{c}");
    let c = preview(json!({"method": "POST", "bodyKind": "xml", "bodyRaw": "<root/>"}));
    assert!(c.contains("--data-raw '<root/>'") && c.contains("Content-Type: application/xml"), "{c}");
}

#[test]
fn form_keys_are_encoded() {
    let c = preview(json!({"method": "POST", "bodyKind": "form-urlencoded", "bodyForm": [row("a b", "1", true), row("f@x", "2", true)]}));
    assert!(c.contains("--data-urlencode 'a+b=1'") && c.contains("--data-urlencode 'f%40x=2'"), "{c}");
}

#[test]
fn post_with_body_and_redirects_lets_curl_turn_a_303_into_a_get() {
    let c = preview(json!({"method": "POST", "bodyKind": "raw", "bodyRaw": "x"}));
    assert!(!c.contains("-X") && c.contains("--post301 --post302"), "{c}");
    let c = preview(json!({"method": "POST", "bodyKind": "raw", "bodyRaw": "x", "followRedirects": false}));
    assert!(c.contains("-X POST") && !c.contains("--post30"), "{c}");
    let c = preview(json!({"method": "PUT", "bodyKind": "raw", "bodyRaw": "x"}));
    assert!(c.contains("-X PUT") && !c.contains("--post30"), "{c}");
}

#[test]
fn user_headers_override_the_generated_ones() {
    let c = preview(json!({"method": "POST", "bodyKind": "json", "bodyRaw": "{}", "authKind": "bearer", "authBearer": {"token": "t"},
        "headers": [row("content-type", "application/vnd.api+json", true), row("AUTHORIZATION", "Token z", true)]}));
    assert_eq!(c.matches("Content-Type").count() + c.matches("content-type").count(), 1, "{c}");
    assert!(!c.contains("Bearer t") && c.contains("Token z"), "{c}");
}

#[test]
fn network_options() {
    assert!(preview(json!({"verifyTls": false})).contains("--insecure"));
    assert!(!preview(json!({"verifyTls": true})).contains("--insecure"));
    assert!(preview(json!({"followRedirects": true})).contains(" -L "));
    assert!(!preview(json!({"followRedirects": false})).contains("-L"));
    assert!(preview(json!({"timeoutMs": 15000})).contains("--max-time 15"));
    assert!(preview(json!({"timeoutMs": 200})).contains("--max-time 1"));
}

#[test]
fn single_quotes_are_escaped() {
    assert!(preview(json!({"method": "POST", "bodyKind": "raw", "bodyRaw": "it's alive"})).contains("--data-raw 'it'\\''s alive'"));
    assert!(preview(json!({"headers": [row("X-Name", "O'Reilly", true)]})).contains("-H 'X-Name: O'\\''Reilly'"));
}

#[test]
fn variables_stay_references() {
    let c = preview(json!({"url": "${env:API_BASE}/health", "headers": [row("X-Key", "${env:KEY}", true)]}));
    assert!(c.contains("\"${API_BASE}\"") && c.contains("\"${KEY}\""), "{c}");
    assert!(!c.contains("${env:"));
}

// ---- buildTokenCurl ----

#[test]
fn token_request_header_mode() {
    let c = token_preview(oauth(json!({"clientId": "id", "clientSecret": "secret"})));
    assert!(c.contains("-X POST") && c.contains("https://auth.example.com/token"), "{c}");
    assert!(c.contains("Content-Type: application/x-www-form-urlencoded"));
    assert!(c.contains(&format!("Authorization: Basic {}", b64("id:secret"))));
    assert!(c.contains("--data-urlencode 'grant_type=client_credentials'"));
    assert!(!c.contains("client_id") && !c.contains("client_secret") && !c.contains("scope"), "{c}");
}

#[test]
fn token_request_encodes_id_and_secret_for_the_basic_header() {
    let c = token_preview(oauth(json!({"clientId": "a b", "clientSecret": "p@ss:w/rd"})));
    assert!(c.contains(&format!("Basic {}", b64("a%20b:p%40ss%3Aw%2Frd"))), "{c}");
}

#[test]
fn token_request_body_mode_scope_and_options() {
    let c = token_preview(oauth(json!({"clientId": "id'x", "clientSecret": "sec'ret", "clientAuth": "body", "scope": "read write"})));
    assert!(c.contains("--data-urlencode 'grant_type=client_credentials'"));
    assert!(c.contains("client_id=id'\\''x") && c.contains("client_secret=sec'\\''ret"), "{c}");
    assert!(c.contains("--data-urlencode 'scope=read write'") && !c.contains("Authorization:"), "{c}");
    let c = token_preview({
        let mut o = oauth(json!({}));
        o["verifyTls"] = json!(false);
        o["timeoutMs"] = json!(10000);
        o
    });
    assert!(c.contains("--insecure") && c.contains("--max-time 10"), "{c}");
}

#[test]
fn token_target_without_oauth_shows_the_request() {
    assert_eq!(copy_curl(&cfg(json!({})), "/ws", "token", Platform::Mac), preview(json!({})));
}

#[test]
fn windows_preview_uses_curl_exe_and_powershell_quoting() {
    let c = copy_curl(&cfg(json!({"url": "https://h/${env:P}", "headers": [row("X-A", "it's", true)]})), "C:\\ws", "request", Platform::Windows);
    assert!(c.starts_with("curl.exe "), "{c}");
    assert!(c.contains("$env:P") && c.contains("'X-A: it''s'"), "{c}");
}

// ---- adapter ----

#[test]
fn detect_matches_any_folder() {
    let host = MockHost::install();
    let project = host.invocation().project().unwrap();
    let d = HttpRequest.detect(&project, "/anywhere");
    assert_eq!(d.defaults["type"], "http-request");
    assert_eq!(d.defaults["typeOptions"]["method"], "GET");
    assert_eq!(d.defaults["typeOptions"]["timeoutMs"], 30000);
    assert_eq!(d.defaults["typeOptions"]["authOAuthClientCredentials"]["clientAuth"], "header");
    assert_eq!(d.context, json!({}));
    assert!(d.pending.is_empty());
}

#[test]
fn needs_no_folder_pick() {
    assert!(!HttpRequest.needs_folder_pick());
}

#[test]
fn http_request_context_golden() {
    let host = MockHost::install();
    let project = host.invocation().project().unwrap();
    let ctx = HttpRequest.detect(&project, "/ws").context;
    let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/http-request.context.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
}

#[test]
fn validate_rules() {
    assert!(HttpRequest.validate(&cfg(json!({}))).is_empty());
    let keys = |c: RunConfig| HttpRequest.validate(&c).into_iter().map(|e| e.field_key).collect::<Vec<_>>();
    assert_eq!(keys(cfg(json!({"url": "  "}))), ["typeOptions.url"]);
    assert_eq!(keys(cfg(json!({"method": "CUSTOM", "customMethod": " "}))), ["typeOptions.customMethod"]);
    assert!(keys(cfg(json!({"method": "CUSTOM", "customMethod": "PROPFIND"}))).is_empty());
    assert_eq!(
        keys(cfg(oauth(json!({"tokenUrl": "", "clientId": " "})))),
        ["typeOptions.authOAuthClientCredentials.tokenUrl", "typeOptions.authOAuthClientCredentials.clientId"]
    );
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn rendered(args: &[Word], p: Platform) -> Vec<String> {
    args.iter().map(|a| a.render_arg(p)).collect()
}

#[test]
fn launch_runs_curl_with_status_line_and_headers() {
    let _h = MockHost::install();
    for p in [Platform::Mac, Platform::Linux, Platform::Windows] {
        let s = HttpRequest.launch(&cfg(json!({"method": "POST", "bodyKind": "json", "bodyRaw": "{\"a\": 1}"})), &ctx_for(p)).unwrap();
        assert_eq!(s.program, Word::lit(if p.is_windows() { "curl.exe" } else { "curl" }));
        assert!(s.files.is_empty() && s.env.is_empty() && s.on_exit.is_none());
        let a = rendered(&s.args, Platform::Mac);
        assert_eq!(&a[..2], ["'-sS'", "'-i'"]);
        let pos = a.iter().position(|x| x == "'--data-raw'").unwrap();
        assert_eq!(a[pos + 1], "'{\"a\": 1}'");
    }
}

#[test]
fn windows_body_quotes_survive_native_argument_passing() {
    let _h = MockHost::install();
    let s = HttpRequest.launch(&cfg(json!({"method": "POST", "bodyKind": "json", "bodyRaw": "{\"a\": \"b c\"}"})), &ctx_for(Platform::Windows)).unwrap();
    let a = rendered(&s.args, Platform::Windows);
    assert!(a.contains(&r#"'{\"a\": \"b c\"}'"#.to_string()), "{a:?}");
}

#[test]
fn empty_url_does_not_launch() {
    let _h = MockHost::install();
    assert!(HttpRequest.launch(&cfg(json!({"url": " "})), &ctx_for(Platform::Mac)).is_err());
}

#[test]
fn variable_references_become_shell_expansions_in_the_launch_script() {
    let _h = MockHost::install();
    let s = HttpRequest
        .launch(&cfg(json!({"authKind": "bearer", "authBearer": {"token": "${env:TOK}"}, "url": "${workspaceFolder}/x"})), &ctx_for(Platform::Mac))
        .unwrap();
    let text = &s.files[0].1;
    assert!(text.contains("'curl' '-K' \"${RCM_CURL_CFG}\" '-sS' '-i' '/ws/x'"), "{text}");
    assert!(text.contains("\"$(rcm_cq 'Authorization: Bearer '\"${TOK}\")\""), "{text}");
}

/// I6: what a run sends as credentials (or any header) never is an argument of curl: argv is
/// readable by every local user. The helper writes it to a 0600 config file passed with `-K`.
#[test]
fn secrets_never_reach_curl_arguments() {
    let _h = MockHost::install();
    let cases = [
        json!({"authKind": "basic", "authBasic": {"username": "u", "password": "pw-SECRET"}}),
        json!({"authKind": "basic", "authBasic": {"username": "u", "password": "${env:PW}SECRET"}}),
        json!({"authKind": "bearer", "authBearer": {"token": "tok-SECRET"}}),
        json!({"authKind": "apiKey", "authApiKey": {"name": "X-Key", "value": "key-SECRET", "location": "header"}}),
        json!({"authKind": "apiKey", "authApiKey": {"name": "key", "value": "key-SECRET", "location": "query"}}),
        json!({"headers": [row("X-Token", "hdr-SECRET", true)]}),
        oauth(json!({"clientId": "id", "clientSecret": "cs-SECRET"})),
        oauth(json!({"clientId": "id", "clientSecret": "cs-SECRET", "clientAuth": "body"})),
        json!({"proxyMode": "custom", "proxyUrl": "http://user:px-SECRET@proxy.example.com:3128"}),
    ];
    for p in [Platform::Mac, Platform::Windows] {
        for c in &cases {
            let s = HttpRequest.launch(&cfg(c.clone()), &ctx_for(p)).unwrap();
            assert!(s.args.iter().all(|a| !a.render(p).contains("SECRET") && !a.render(p).contains(&b64("u:pw-SECRET"))), "{p:?} {c}");
            let text = &s.files.first().unwrap_or_else(|| panic!("{p:?} {c}: no helper")).1;
            let curl_lines: Vec<&str> = text.lines().filter(|l| l.contains("curl")).collect();
            assert!(!curl_lines.is_empty(), "{text}");
            for l in &curl_lines {
                let k = if p.is_windows() { "'-K' \"$env:RCM_CURL_CFG\"" } else { "'-K' \"${RCM_CURL_CFG}\"" };
                assert!(!l.contains("SECRET") && !l.contains(&b64("u:pw-SECRET")) && l.contains(k), "{p:?} {c}: {l}");
            }
            if p.is_windows() {
                assert!(text.contains("$env:RCM_CURL_CFG = [IO.Path]::ChangeExtension($PSCommandPath, '.cfg')") && text.contains("Remove-Item -LiteralPath $env:RCM_CURL_CFG"), "{text}");
            } else {
                let umask = text.find("umask 077").unwrap();
                assert!(umask < text.find("> \"$RCM_CURL_CFG\"").unwrap() && text.contains("trap 'rm -f \"$RCM_CURL_CFG\"' EXIT"), "{text}");
            }
        }
    }
    // Without anything secret the request runs as before, without a helper.
    let s = HttpRequest.launch(&cfg(json!({"method": "POST", "bodyKind": "json", "bodyRaw": "{}"})), &ctx_for(Platform::Mac)).unwrap();
    assert_eq!(s.program, Word::lit("curl"));
}

fn plugin_file(ext: &str, root: &str) -> String {
    let dir = openidea_plugin::host::fs::plugin_dir().unwrap();
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    format!("{dir}{sep}launch-{}-rcm-x_http{ext}", crate::util::hash::fnv1a64_hex(root))
}

#[test]
fn oauth_runs_a_helper_script() {
    let _h = MockHost::install();
    let c = cfg(oauth(json!({"clientId": "id", "clientSecret": "${env:SECRET}"})));
    let s = HttpRequest.launch(&c, &ctx_for(Platform::Mac)).unwrap();
    let file = plugin_file(".sh", "/ws");
    assert_eq!((s.program.clone(), s.args.clone()), (Word::lit("sh"), vec![Word::lit(&file)]));
    let text = &s.files[0].1;
    assert_eq!(s.files[0].0, file);
    assert!(text.contains("\nresp=$('curl' '-K' \"${RCM_CURL_CFG}\" '-sS' '--fail' '-X' 'POST' 'https://auth.example.com/token' "), "{text}");
    assert!(text.contains("'--basic'") && text.contains("printf '%s = \"%s\"\\n' user \"$(rcm_cq 'id:'\"${SECRET}\")\""), "{text}");
    assert!(text.contains("export RCM_OAUTH_TOKEN\n{\n"), "{text}");
    assert!(text.contains("\"$(rcm_cq 'Authorization: Bearer '\"${RCM_OAUTH_TOKEN}\")\""), "{text}");
    assert!(text.ends_with("'curl' '-K' \"${RCM_CURL_CFG}\" '-sS' '-i' 'https://example.com/api' '-L' '--max-redirs' '5' '--max-time' '30'\nexit $?\n"), "{text}");

    let s = HttpRequest.launch(&c, &ctx_for(Platform::Windows)).unwrap();
    let file = plugin_file(".ps1", "C:\\ws");
    assert_eq!(s.program, Word::lit("powershell"));
    assert_eq!(s.args, ["-NoProfile", "-NonInteractive", "-File", file.as_str()].map(Word::lit));
    let text = &s.files[0].1;
    assert!(text.contains("$resp = (& 'curl.exe' '-K' \"$env:RCM_CURL_CFG\" '-sS' '--fail' '-X' 'POST' 'https://auth.example.com/token' "), "{text}");
    assert!(text.contains("ConvertFrom-Json") && text.contains("$env:RCM_OAUTH_TOKEN = $tok"), "{text}");
    assert!(text.contains("& 'curl.exe' '-K' \"$env:RCM_CURL_CFG\" '-sS' '-i'") && text.ends_with("exit $code\r\n"), "{text}");
    assert!(text.contains("(RcmCq ('id:' + $env:SECRET))"), "{text}");
    assert!(text.contains("(RcmCq ('Authorization: Bearer ' + $env:RCM_OAUTH_TOKEN))"), "{text}");
}

#[test]
fn a_stored_assert_script_is_announced_in_the_console() {
    let _h = MockHost::install();
    let c = cfg(json!({"assertScript": "if ($status !== 200) throw 1;"}));
    let s = HttpRequest.launch(&c, &ctx_for(Platform::Mac)).unwrap();
    assert_eq!(s.program, Word::lit("sh"));
    let text = &s.files[0].1;
    assert!(text.starts_with("#!/bin/sh\nprintf '%s\\n' 'Assert scripts aren'\\''t run in OpenIDEA yet \u{2014} this request passes on any 2xx.'\nexec 'curl' '-sS' '-i' "), "{text}");
    let s = HttpRequest.launch(&c, &ctx_for(Platform::Windows)).unwrap();
    assert_eq!(s.program, Word::lit("powershell"));
    let text = &s.files[0].1;
    assert!(text.contains("Write-Host 'Assert scripts aren''t run") && text.contains("& 'curl.exe' '-sS' '-i' ") && !text.contains("ConvertFrom-Json"), "{text}");
    // Both together: notice first, then the token step.
    let mut o = oauth(json!({}));
    o["assertScript"] = json!("x");
    let s = HttpRequest.launch(&cfg(o), &ctx_for(Platform::Mac)).unwrap();
    let text = &s.files[0].1;
    assert!(text.find("printf").unwrap() < text.find("resp=$(").unwrap(), "{text}");
    // Blank or absent: no helper.
    for v in ["", "  "] {
        let s = HttpRequest.launch(&cfg(json!({"assertScript": v})), &ctx_for(Platform::Mac)).unwrap();
        assert_eq!(s.program, Word::lit("curl"));
    }
}

// ---- editor messages ----

fn act(cmd: &str, msg: Value) -> Option<Vec<Value>> {
    let mut s = EditorSession::new(crate::editor::Mode::Create, "http-request", "/ws", "");
    HttpRequest.editor_actions().unwrap().on_message(cmd, &msg, &mut s)
}

#[test]
fn copy_curl_posts_the_command_back_for_an_unsaved_form() {
    let _h = MockHost::install();
    crate::util::platform::set_for_test(Platform::Mac);
    let to = base();
    let replies = act("copyCurl", json!({"cmd": "copyCurl", "target": "request", "config": {"type": "http-request", "name": "", "typeOptions": to}})).unwrap();
    assert_eq!(replies, vec![json!({"cmd": "curlResult", "curl": "curl 'https://example.com/api' -L --max-redirs 5 --max-time 30"})]);
    let mut o = base();
    o["authKind"] = json!("oauth-client-credentials");
    let replies = act("copyCurl", json!({"target": "token", "config": {"typeOptions": o}})).unwrap();
    assert!(replies[0]["curl"].as_str().unwrap().contains("grant_type=client_credentials"));
}

#[test]
fn execute_unsaved_and_unknown_messages() {
    let r = act("executeUnsaved", json!({})).unwrap();
    assert_eq!(r[0]["cmd"], "error");
    assert!(act("loadTasks", json!({})).is_none());
}

// ---- the real curl against a local server ----

fn serve(responses: Vec<&'static str>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for r in responses {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).unwrap();
            seen.push(String::from_utf8_lossy(&buf[..n]).to_string());
            s.write_all(r.as_bytes()).unwrap();
        }
        seen
    });
    (port, h)
}

fn have_curl() -> bool {
    std::process::Command::new("curl").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn run_script(c: &RunConfig, env: &[(&str, &str)]) -> (String, i32) {
    let dir = std::env::temp_dir().join(format!("rcm-http-{}-{}", std::process::id(), std::thread::current().name().unwrap_or("t").replace("::", "_")));
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: dir.to_string_lossy().into(), workspace_folder_name: "w".into(), platform: Platform::Mac };
    let mut spec = HttpRequest.launch(c, &ctx).unwrap();
    // The helper file of OAuth lives in the plugin directory of the mock; keep it inside the test dir.
    for (path, text) in spec.files.iter_mut() {
        let local = dir.join("helper.sh").to_string_lossy().to_string();
        for a in spec.args.iter_mut() {
            if *a == Word::lit(path) {
                *a = Word::lit(&local);
            }
        }
        *path = local;
        let _ = text;
    }
    let script = dir.join("run.sh");
    std::fs::write(&script, crate::launch::render_script(&spec, "t", Platform::Mac)).unwrap();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg(&script);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".cfg")).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(left.is_empty(), "the curl config file is removed: {left:?}");
    (String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr), out.status.code().unwrap_or(-1))
}

#[test]
fn real_curl_prints_status_line_headers_and_body() {
    let _h = MockHost::install();
    if !have_curl() {
        eprintln!("SKIPPED: curl is not installed");
        return;
    }
    let (port, server) = serve(vec!["HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nnope!"]);
    let c = cfg(json!({
        "url": format!("http://127.0.0.1:{port}/${{env:RCM_T_PATH}}"), "method": "POST", "bodyKind": "json", "bodyRaw": "{\"k\": \"it's\"}",
        "queryParams": [row("q", "a b", true)], "authKind": "bearer", "authBearer": {"token": "${env:RCM_T_TOKEN}"}
    }));
    let (out, code) = run_script(&c, &[("RCM_T_PATH", "things"), ("RCM_T_TOKEN", "s3cret")]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("HTTP/1.1 404 Not Found") && out.contains("Content-Type: text/plain") && out.ends_with("nope!"), "{out}");
    let request = &server.join().unwrap()[0];
    assert!(request.starts_with("POST /things?q=a%20b HTTP/1.1"), "{request}");
    assert!(request.contains("Authorization: Bearer s3cret") && request.contains("Content-Type: application/json"), "{request}");
    assert!(request.ends_with("{\"k\": \"it's\"}"), "{request}");
}

/// I6: values are quoted for curl's config syntax: quotes and backslashes arrive as they are, a
/// line break cannot start another option.
#[test]
fn real_curl_config_file_keeps_odd_values_intact() {
    let _h = MockHost::install();
    if !have_curl() {
        return;
    }
    let (port, server) = serve(vec!["HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"]);
    let c = cfg(json!({"url": format!("http://127.0.0.1:{port}/x"), "authKind": "bearer", "authBearer": {"token": "${env:RCM_T_TOKEN}"}}));
    let (out, code) = run_script(&c, &[("RCM_T_TOKEN", "a\"b\\c\nurl = \"http://127.0.0.1:1/evil\"")]);
    assert_eq!(code, 0, "{out}");
    let request = &server.join().unwrap()[0];
    assert!(request.starts_with("GET /x "), "{request}");
    assert!(request.contains("Authorization: Bearer a\"b\\curl = \"http://127.0.0.1:1/evil\"\r\n"), "{request}");
}

#[test]
fn real_curl_connection_failure_is_a_nonzero_exit() {
    let _h = MockHost::install();
    if !have_curl() {
        return;
    }
    let (out, code) = run_script(&cfg(json!({"url": "http://127.0.0.1:1/"})), &[]);
    assert_ne!(code, 0, "{out}");
}

#[test]
fn real_oauth_helper_fetches_the_token_then_sends_it() {
    let _h = MockHost::install();
    if !have_curl() {
        return;
    }
    let (token_port, token_server) = serve(vec!["HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"access_token\": \"tok-123\", \"expires_in\": 60}"]);
    let (port, server) = serve(vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"]);
    let c = cfg(json!({
        "url": format!("http://127.0.0.1:{port}/data"),
        "authKind": "oauth-client-credentials",
        "authOAuthClientCredentials": {"tokenUrl": format!("http://127.0.0.1:{token_port}/token"), "clientId": "cid", "clientSecret": "${env:RCM_T_SECRET}", "scope": "read", "clientAuth": "body"}
    }));
    let (out, code) = run_script(&c, &[("RCM_T_SECRET", "shh")]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("HTTP/1.1 200 OK") && out.ends_with("ok"), "{out}");
    let token_request = &token_server.join().unwrap()[0];
    assert!(token_request.starts_with("POST /token "), "{token_request}");
    assert!(token_request.ends_with("grant_type=client_credentials&client_id=cid&client_secret=shh&scope=read"), "{token_request}");
    assert!(server.join().unwrap()[0].contains("Authorization: Bearer tok-123"));
}

#[test]
fn the_proxy_follows_the_proxy_mode() {
    // System (and configurations without the field, e.g. written by the VS Code extension): curl's own.
    for over in [json!({}), json!({"proxyMode": "system", "proxyUrl": "http://ignored:1"})] {
        let c = preview(over);
        assert!(!c.contains("--proxy") && !c.contains("--noproxy"), "{c}");
    }
    // No proxy: off for every host, whatever the environment or ~/.curlrc say.
    assert!(preview(json!({"proxyMode": "none"})).contains("--noproxy '*'"));
    // Custom: the proxy and the hosts that skip it.
    let c = preview(json!({"proxyMode": "custom", "proxyUrl": " http://proxy.example.com:3128 ", "proxyBypass": "localhost, .internal.example.com\n127.0.0.1"}));
    assert!(c.contains("--proxy 'http://proxy.example.com:3128'") && c.contains("--noproxy 'localhost,.internal.example.com,127.0.0.1'"), "{c}");
    // The token request of OAuth goes the same way.
    let mut over = oauth(json!({}));
    over["proxyMode"] = json!("none");
    let t = token_preview(over);
    assert!(t.contains("--noproxy '*'"), "{t}");
}

#[test]
fn a_custom_proxy_needs_its_url() {
    let errs = HttpRequest.validate(&cfg(json!({"proxyMode": "custom", "proxyUrl": " "})));
    assert!(errs.iter().any(|e| e.field_key.ends_with("proxyUrl")), "{errs:?}");
    assert!(HttpRequest.validate(&cfg(json!({"proxyMode": "none"}))).is_empty());
}

#[test]
fn a_custom_proxy_reaches_curl_through_the_config_file() {
    let _h = MockHost::install();
    let s = HttpRequest.launch(&cfg(json!({"proxyMode": "custom", "proxyUrl": "http://u:p@proxy:3128", "proxyBypass": "localhost"})), &ctx_for(Platform::Mac)).unwrap();
    let text = &s.files.first().expect("a helper").1;
    assert!(text.contains("printf '%s = \"%s\"\\n' proxy \"$(rcm_cq 'http://u:p@proxy:3128')\""), "{text}");
    assert!(text.contains("'--noproxy' 'localhost'"), "{text}");
}

#[test]
fn placeholders_are_filled_with_remembered_values_else_defaults() {
    let _h = MockHost::install().with_capabilities(&["storage"]);
    let c = cfg(json!({"url": "https://a-{ENV:dev}.de/x"}));
    let url = || {
        let s = HttpRequest.launch(&c, &ctx_for(Platform::Mac)).unwrap();
        rendered(&s.args, Platform::Mac).into_iter().find(|a| a.contains("https://")).unwrap()
    };
    assert_eq!(url(), "'https://a-dev.de/x'");
    assert!(copy_curl(&c, "/ws", "request", Platform::Mac).contains("https://a-dev.de/x"));
    placeholders::remember("/ws", &std::collections::HashMap::from([("OLD".to_string(), "x".to_string())]));
    placeholders::remember("/ws", &std::collections::HashMap::from([("ENV".to_string(), "prod".to_string())]));
    assert_eq!(url(), "'https://a-prod.de/x'");
    assert!(copy_curl(&c, "/ws", "request", Platform::Mac).contains("https://a-prod.de/x"));
    let kept = placeholders::remembered("/ws");
    assert_eq!((kept["OLD"].as_str(), kept["ENV"].as_str()), ("x", "prod"));
    assert!(placeholders::remembered("/other").is_empty(), "per project");
}
