//! `{NAME:DEFAULT}` placeholders in the text fields of an HTTP request (URL, query rows, headers,
//! body, auth, proxy: every string of `typeOptions`). NAME starts with a letter or `_`, then
//! letters, digits, `_`, `-`, `.`; the colon is required (`{NAME:}` is an empty default) and the
//! default runs to the first `}`. A `{` right after `$` is not one: `${env:X}` keeps its meaning.
//!
//! A tree Run asks for the values first (the `placeholders` dialog); they are remembered per
//! project and name in plugin storage (never in run.json). Every launch fills the placeholders
//! with the remembered values, else the defaults.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::model::RunConfig;

static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([A-Za-z_][A-Za-z0-9_.\-]*):([^{}]*)\}").expect("built-in pattern"));

/// A placeholder as first seen in the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub name: String,
    pub default: String,
}

/// The placeholders of `s` as `(range, name, default)`; `${…}` excluded.
fn matches(s: &str) -> impl Iterator<Item = (std::ops::Range<usize>, &str, &str)> {
    PLACEHOLDER.captures_iter(s).filter_map(move |c| {
        let m = c.get(0)?;
        if s[..m.start()].ends_with('$') {
            return None;
        }
        Some((m.range(), c.get(1)?.as_str(), c.get(2)?.as_str()))
    })
}

fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

/// The fields of `typeOptions` the request sends, as curl's arguments are built from them: the
/// selected auth and body, a custom proxy, a custom method. The others (and the assert script,
/// which never runs) are not asked for.
fn sent_fields(cfg: &RunConfig) -> Vec<&'static str> {
    let mut keys = vec!["url", "queryParams", "headers"];
    if cfg.opt_str("method") == "CUSTOM" {
        keys.push("customMethod");
    }
    match cfg.opt_str("authKind") {
        "basic" => keys.push("authBasic"),
        "bearer" => keys.push("authBearer"),
        "apiKey" => keys.push("authApiKey"),
        "oauth-client-credentials" => keys.push("authOAuthClientCredentials"),
        _ => {}
    }
    match cfg.opt_str("bodyKind") {
        "json" | "raw" | "xml" => keys.push("bodyRaw"),
        "form-urlencoded" => keys.push("bodyForm"),
        _ => {}
    }
    if cfg.opt_str("proxyMode") == "custom" {
        keys.extend(["proxyUrl", "proxyBypass"]);
    }
    keys
}

/// The distinct placeholders of the fields `cfg` sends, the URL's first, then in field order; the
/// first default of a name wins.
pub fn find(cfg: &RunConfig) -> Vec<Placeholder> {
    let mut texts = Vec::new();
    for key in sent_fields(cfg) {
        if let Some(v) = cfg.opt(key) {
            strings(v, &mut texts);
        }
    }
    let mut out: Vec<Placeholder> = Vec::new();
    for t in texts {
        for (_, name, default) in matches(t) {
            if !out.iter().any(|p| p.name == name) {
                out.push(Placeholder { name: name.to_string(), default: default.to_string() });
            }
        }
    }
    out
}

/// `s` with each placeholder replaced by its value in `values`, else its default.
pub fn substitute_str(s: &str, values: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    for (range, name, default) in matches(s) {
        out.push_str(&s[at..range.start]);
        out.push_str(values.get(name).map_or(default, String::as_str));
        at = range.end;
    }
    out.push_str(&s[at..]);
    out
}

fn substitute_value(v: &mut Value, values: &HashMap<String, String>) {
    match v {
        Value::String(s) => *s = substitute_str(s, values),
        Value::Array(a) => a.iter_mut().for_each(|x| substitute_value(x, values)),
        Value::Object(o) => o.values_mut().for_each(|x| substitute_value(x, values)),
        _ => {}
    }
}

/// `cfg` with every string of its `typeOptions` substituted. A name without a value takes its
/// first default ([`find`]) everywhere, as the dialog shows it.
pub fn substitute(cfg: &RunConfig, values: &HashMap<String, String>) -> RunConfig {
    let mut all = values.clone();
    for p in find(cfg) {
        all.entry(p.name).or_insert(p.default);
    }
    let mut v = cfg.to_value();
    if let Some(opts) = v.get_mut("typeOptions") {
        substitute_value(opts, &all);
    }
    RunConfig::from_value(v).unwrap_or_else(|_| cfg.clone())
}

fn storage_key(root: &str) -> String {
    format!("http-placeholders:{root}")
}

/// The last values the user ran with in project `root`, by name.
pub fn remembered(root: &str) -> HashMap<String, String> {
    openidea_plugin::host::storage::get(&storage_key(root))
        .ok()
        .flatten()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Remembers `values` for project `root` (merged: names of other requests keep theirs).
pub fn remember(root: &str, values: &HashMap<String, String>) {
    let mut all = remembered(root);
    all.extend(values.iter().map(|(k, v)| (k.clone(), v.clone())));
    let text = serde_json::to_string(&all).unwrap_or_default();
    if let Err(e) = openidea_plugin::host::storage::set(&storage_key(root), &text) {
        openidea_plugin::host::log(openidea_plugin::LogLevel::Warn, &format!("placeholder values not remembered: {e}"));
    }
}

/// `cfg` as it runs in project `root`: placeholders filled with the remembered values, else the
/// defaults (`cfg` itself when it has none).
pub fn resolved(root: &str, cfg: &RunConfig) -> RunConfig {
    if find(cfg).is_empty() {
        return cfg.clone();
    }
    substitute(cfg, &remembered(root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn req(opts: Value) -> RunConfig {
        RunConfig::from_value(json!({"id":"a","name":"a","type":"http-request","typeOptions":opts})).unwrap()
    }

    fn p(name: &str, default: &str) -> Placeholder {
        Placeholder { name: name.into(), default: default.into() }
    }

    #[test]
    fn finds_distinct_names_url_first() {
        let c = req(json!({"url":"https://a-{ENV:dev}.x.de/{ENV:prod}/{ID:}","method":"GET"}));
        assert_eq!(find(&c), vec![p("ENV", "dev"), p("ID", "")]);
    }

    #[test]
    fn json_bodies_and_env_references_are_not_placeholders() {
        let c = req(json!({"url":"https://x.de/${env:HOME}","bodyRaw":"{\"a\":1, \"b\":{\"c\":2}}","proxyUrl":"${HOST:x}"}));
        assert!(find(&c).is_empty(), "{:?}", find(&c));
    }

    #[test]
    fn every_text_field_counts() {
        let c = req(json!({"url":"https://x.de",
            "headers":[{"key":"Authorization","value":"Bearer {TOKEN:abc}","enabled":true}],
            "queryParams":[{"key":"page","value":"{PAGE:1}","enabled":true}],
            "authKind":"basic","authBasic":{"username":"{USER:me}","password":""}}));
        let names: Vec<String> = find(&c).into_iter().map(|p| p.name).collect();
        for n in ["TOKEN", "PAGE", "USER"] {
            assert!(names.contains(&n.to_string()), "{n} in {names:?}");
        }
    }

    #[test]
    fn one_name_gets_one_value_its_first_default() {
        let c = req(json!({"url":"https://api-{ENV:dev}.x.de","headers":[{"key":"X-Env","value":"{ENV:prod}","enabled":true}]}));
        let s = substitute(&c, &HashMap::new());
        assert_eq!(s.opt_str("url"), "https://api-dev.x.de");
        assert_eq!(s.opt("headers").unwrap()[0]["value"], "dev");
    }

    #[test]
    fn fields_that_are_not_sent_are_not_asked_for() {
        let c = req(json!({"url":"https://x.de","authKind":"bearer","authBearer":{"token":"{TOKEN:t}"},
            "authBasic":{"username":"{USER:me}","password":""},"bodyKind":"none","bodyRaw":"{\"a\":\"{BODY:b}\"}",
            "bodyForm":[{"key":"k","value":"{FORM:f}","enabled":true}],"proxyMode":"system","proxyUrl":"http://{PROXY:p}:8080",
            "assertScript":"expect(res).eql({status:200})"}));
        let names: Vec<String> = find(&c).into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["TOKEN".to_string()]);
        let c = req(json!({"url":"https://x.de","bodyKind":"json","bodyRaw":"{\"a\":\"{BODY:b}\"}","proxyMode":"custom","proxyUrl":"http://{PROXY:p}:8080"}));
        let names: Vec<String> = find(&c).into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["BODY".to_string(), "PROXY".to_string()]);
    }

    #[test]
    fn substitution_uses_values_then_defaults() {
        let c = req(json!({"url":"https://a-{ENV:dev}.x.de/{ENV:prod}/{ID:}/${env:HOME}",
            "headers":[{"key":"X-{K:k}","value":"{V:v}","enabled":true}]}));
        let values = HashMap::from([("ENV".to_string(), "prod".to_string())]);
        let s = substitute(&c, &values);
        assert_eq!(s.opt_str("url"), "https://a-prod.x.de/prod//${env:HOME}");
        assert_eq!(s.opt("headers").unwrap()[0], json!({"key":"X-k","value":"v","enabled":true}));
        assert_eq!(substitute_str("{A:1}{B:2}", &HashMap::new()), "12");
    }
}
