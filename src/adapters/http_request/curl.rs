//! The curl argument lists of an HTTP request: port of `src/services/buildCurlCommand.ts` and the
//! request building of `HttpRequestRunner.ts` (`buildUrl`, `buildHeaders`, `encodeBody`, the OAuth 2
//! token request).
//!
//! Values are [`Word`]s: `${env:X}` stays a reference the shell expands at launch (or, in the copy
//! preview, shows as `"${X}"`). Two consequences: query values that are references are not
//! percent-encoded (the TS code resolved them first), and a Basic header made from references is
//! sent through `--basic -u user:pass` instead of a precomputed base64 header.

use crate::model::RunConfig;
use crate::util::platform::Platform;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, VarCtx};

/// The shell variable that carries the fetched OAuth token from the token call to the request.
pub const TOKEN_VAR: &str = "RCM_OAUTH_TOKEN";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// What a run executes: quiet, with the status line and headers in the output (`-sS -i`).
    Run,
    /// What `copyCurl` shows: the OAuth bearer is the `<access_token>` placeholder.
    Preview,
}

/// The arguments (without the program) of the request, and of the token request when OAuth is on.
pub struct Built {
    pub token: Option<Vec<Word>>,
    pub request: Vec<Word>,
}

fn lit(s: &str) -> Word {
    Word::lit(s)
}

fn cat(parts: &[Word]) -> Word {
    Word(parts.iter().flat_map(|w| w.0.iter().cloned()).collect())
}

/// The text of a word made only of literals.
fn plain(w: &Word) -> Option<String> {
    let mut out = String::new();
    for s in &w.0 {
        match s {
            Seg::Lit(l) => out.push_str(l),
            Seg::Env(_) => return None,
        }
    }
    Some(out)
}

fn is_empty(w: &Word) -> bool {
    w.0.iter().all(|s| matches!(s, Seg::Lit(l) if l.is_empty()))
}

/// `encodeURIComponent`.
pub fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Percent-encodes the literal parts of a word; references stay as they are.
fn encoded(w: &Word) -> Word {
    Word(w.0.iter().map(|s| match s {
        Seg::Lit(l) => Seg::Lit(encode_component(l)),
        e => e.clone(),
    }).collect())
}

pub fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

struct Row {
    key: Word,
    value: Word,
}

/// The enabled rows with a key, variables resolved.
fn rows(cfg: &RunConfig, key: &str, vars: &VarCtx) -> Vec<Row> {
    let Some(serde_json::Value::Array(items)) = cfg.opt(key) else { return Vec::new() };
    items
        .iter()
        .filter(|r| r.get("enabled").and_then(|e| e.as_bool()) != Some(false))
        .filter_map(|r| {
            let k = r.get("key").and_then(|k| k.as_str()).filter(|k| !k.is_empty())?;
            Some(Row { key: resolve(k, vars), value: resolve(r.get("value").and_then(|v| v.as_str()).unwrap_or(""), vars) })
        })
        .collect()
}

fn sub(cfg: &RunConfig, key: &str, field: &str) -> String {
    cfg.opt(key).and_then(|o| o.get(field)).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn flag(cfg: &RunConfig, key: &str, default: bool) -> bool {
    cfg.opt(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

fn max_time(cfg: &RunConfig) -> String {
    let ms = cfg.opt("timeoutMs").and_then(|v| v.as_u64()).unwrap_or(30_000);
    (ms / 1000).clamp(1, 600).to_string()
}

/// A form field name: percent-encoded with `+` for spaces, so `name@file` is never read as a file.
fn form_key(key: &Word) -> Word {
    Word(encoded(key).0.into_iter().map(|s| match s {
        Seg::Lit(l) => Seg::Lit(l.replace("%20", "+")),
        e => e,
    }).collect())
}

fn header(name: &str, value: Word) -> [Word; 2] {
    [lit("-H"), cat(&[lit(&format!("{name}: ")), value])]
}

/// `Authorization: Basic …` as a header when both parts are literal, else `--basic -u user:pass`.
fn basic(user: Word, pass: Word) -> Vec<Word> {
    match (plain(&user), plain(&pass)) {
        (Some(u), Some(p)) => header("Authorization", lit(&format!("Basic {}", base64(format!("{u}:{p}").as_bytes())))).to_vec(),
        _ => vec![lit("--basic"), lit("-u"), cat(&[user, lit(":"), pass])],
    }
}

pub fn method_of(cfg: &RunConfig) -> String {
    match cfg.opt_str("method") {
        "CUSTOM" => match cfg.opt_str("customMethod").trim() {
            "" => "GET".to_string(),
            m => m.to_string(),
        },
        "" => "GET".to_string(),
        m => m.to_string(),
    }
}

/// `grant_type=client_credentials` against the token endpoint (`fetchClientCredentialsToken`).
fn token_args(cfg: &RunConfig, vars: &VarCtx, target: Target) -> Vec<Word> {
    let r = |f: &str| resolve(&sub(cfg, "authOAuthClientCredentials", f), vars);
    let (id, secret, scope) = (r("clientId"), r("clientSecret"), r("scope"));
    let by_header = sub(cfg, "authOAuthClientCredentials", "clientAuth") != "body";
    let mut a: Vec<Word> = Vec::new();
    if target == Target::Run {
        a.extend([lit("-sS"), lit("--fail")]);
    }
    a.extend([lit("-X"), lit("POST"), r("tokenUrl")]);
    if by_header {
        // RFC 6749 §2.3.1: id and secret are form-encoded before they are joined.
        a.extend(basic(encoded(&id), encoded(&secret)));
    }
    a.extend(header("Content-Type", lit("application/x-www-form-urlencoded")));
    a.extend(header("Accept", lit("application/json")));
    a.extend([lit("--data-urlencode"), lit("grant_type=client_credentials")]);
    if !by_header {
        if !is_empty(&id) {
            a.extend([lit("--data-urlencode"), cat(&[lit("client_id="), id])]);
        }
        if !is_empty(&secret) {
            a.extend([lit("--data-urlencode"), cat(&[lit("client_secret="), secret])]);
        }
    }
    let scope_text = plain(&scope).map(|s| s.trim().to_string());
    if scope_text.as_deref() != Some("") {
        a.extend([lit("--data-urlencode"), cat(&[lit("scope="), scope])]);
    }
    if !flag(cfg, "verifyTls", true) {
        a.push(lit("--insecure"));
    }
    a.extend([lit("--max-time"), lit(&max_time(cfg))]);
    a
}

pub fn build(cfg: &RunConfig, vars: &VarCtx, target: Target) -> Built {
    let method = method_of(cfg);
    let kind = cfg.opt_str("authKind");
    let oauth = kind == "oauth-client-credentials";
    let mut a: Vec<Word> = Vec::new();
    if target == Target::Run {
        a.push(lit("-sS"));
        if method != "HEAD" {
            a.push(lit("-i"));
        }
    }

    let body_kind = cfg.opt_str("bodyKind");
    let body = resolve(cfg.opt_str("bodyRaw"), vars);
    let has_body = match body_kind {
        "json" | "raw" | "xml" => !is_empty(&body),
        "form-urlencoded" => !rows(cfg, "bodyForm", vars).is_empty(),
        _ => false,
    };
    let follow = flag(cfg, "followRedirects", true);
    if method == "HEAD" {
        a.push(lit("-I"));
    } else if method == "POST" && has_body && follow {
        // curl's own POST (data implies it) turns a 303 into a GET; `-X POST` would keep the verb.
    } else if method != "GET" || has_body {
        // Without -X, curl turns a request with data into a POST.
        a.extend([lit("-X"), lit(&method)]);
    }

    // URL, then the query rows and an API key in the query.
    let mut query: Vec<Word> = rows(cfg, "queryParams", vars)
        .into_iter()
        .map(|r| cat(&[encoded(&r.key), lit("="), encoded(&r.value)]))
        .collect();
    let api_name = resolve(&sub(cfg, "authApiKey", "name"), vars);
    let api_value = resolve(&sub(cfg, "authApiKey", "value"), vars);
    let api_key = kind == "apiKey" && !is_empty(&api_name) && !is_empty(&api_value);
    let api_in_query = api_key && sub(cfg, "authApiKey", "location") == "query";
    if api_in_query {
        query.push(cat(&[encoded(&api_name), lit("="), encoded(&api_value)]));
    }
    let mut url = resolve(cfg.opt_str("url"), vars);
    if !query.is_empty() {
        let has_q = url.0.iter().any(|s| matches!(s, Seg::Lit(l) if l.contains('?')));
        let mut joined: Vec<Word> = vec![url, lit(if has_q { "&" } else { "?" })];
        for (i, q) in query.into_iter().enumerate() {
            if i > 0 {
                joined.push(lit("&"));
            }
            joined.push(q);
        }
        url = cat(&joined);
    }
    a.push(url);

    // User headers win over the generated Content-Type and Authorization.
    let user = rows(cfg, "headers", vars);
    let overridden = |name: &str| user.iter().any(|r| plain(&r.key).is_some_and(|k| k.trim().eq_ignore_ascii_case(name)));

    if !overridden("authorization") {
        match kind {
            "basic" => {
                let u = resolve(&sub(cfg, "authBasic", "username"), vars);
                if !is_empty(&u) {
                    a.extend(basic(u, resolve(&sub(cfg, "authBasic", "password"), vars)));
                }
            }
            "bearer" => {
                let t = resolve(&sub(cfg, "authBearer", "token"), vars);
                if !is_empty(&t) {
                    a.extend(header("Authorization", cat(&[lit("Bearer "), t])));
                }
            }
            "oauth-client-credentials" => {
                let token = if target == Target::Preview { lit("<access_token>") } else { Word(vec![Seg::Env(TOKEN_VAR.into())]) };
                a.extend(header("Authorization", cat(&[lit("Bearer "), token])));
            }
            _ => {}
        }
    }
    if api_key && !api_in_query && !plain(&api_name).is_some_and(|n| overridden(&n.to_lowercase())) {
        a.push(lit("-H"));
        a.push(cat(&[api_name, lit(": "), api_value]));
    }
    let content_type = match body_kind {
        "json" => Some("application/json"),
        "xml" => Some("application/xml"),
        "raw" => Some("text/plain"),
        "form-urlencoded" => Some("application/x-www-form-urlencoded"),
        _ => None,
    };
    if let Some(ct) = content_type.filter(|_| has_body && !overridden("content-type")) {
        a.extend(header("Content-Type", lit(ct)));
    }
    for r in user {
        a.extend([lit("-H"), cat(&[r.key, lit(": "), r.value])]);
    }

    match body_kind {
        "json" | "raw" | "xml" if has_body => a.extend([lit("--data-raw"), body]),
        "form-urlencoded" => {
            for r in rows(cfg, "bodyForm", vars) {
                a.extend([lit("--data-urlencode"), cat(&[form_key(&r.key), lit("="), r.value])]);
            }
        }
        _ => {}
    }

    if !flag(cfg, "verifyTls", true) {
        a.push(lit("--insecure"));
    }
    if follow {
        a.extend([lit("-L"), lit("--max-redirs"), lit("5")]);
        if method == "POST" && has_body {
            a.extend([lit("--post301"), lit("--post302")]);
        }
    }
    a.extend([lit("--max-time"), lit(&max_time(cfg))]);

    Built { token: oauth.then(|| token_args(cfg, vars, target)), request: a }
}

/// A command line for display and copying: flags, methods and numbers bare, the rest quoted.
pub fn display(program: &str, args: &[Word], p: Platform) -> String {
    let bare = |w: &Word| {
        plain(w).is_some_and(|t| {
            let flag = t.starts_with('-') && t.len() > 1 && t.chars().skip(1).all(|c| c.is_ascii_alphanumeric() || c == '-');
            let word = !t.is_empty() && (t.chars().all(|c| c.is_ascii_uppercase()) || t.chars().all(|c| c.is_ascii_digit()));
            flag || word
        })
    };
    let mut parts = vec![program.to_string()];
    parts.extend(args.iter().map(|w| if bare(w) { plain(w).unwrap_or_default() } else { w.render_arg(p) }));
    parts.join(" ")
}
