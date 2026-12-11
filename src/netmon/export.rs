//! HAR export and Copy as cURL (ports of `src/shared/har.ts` and `src/shared/curl.ts`).

use serde_json::{json, Value};

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn pairs(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|a| a.iter().filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string()))).collect())
        .unwrap_or_default()
}

/// `application/x-www-form-urlencoded` decoding of one query component (`URLSearchParams`).
fn decode(c: &str) -> String {
    let bytes = c.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The query string of `url` as name / value pairs (none when it has no query).
pub fn query(url: &str) -> Vec<(String, String)> {
    let Some((_, rest)) = url.split_once('?') else { return Vec::new() };
    let q = rest.split('#').next().unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((n, v)) => (decode(n), decode(v)),
            None => (decode(p), String::new()),
        })
        .collect()
}

/// ISO 8601 UTC of epoch ms (`new Date(ms).toISOString()`).
pub fn iso(ms: f64) -> String {
    let ms = ms.max(0.0) as i64;
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn headers(v: &Value) -> Value {
    Value::Array(pairs(v).into_iter().map(|(name, value)| json!({"name": name, "value": value})).collect())
}

fn size(body: &Value) -> Value {
    body.get("size").cloned().filter(|v| !v.is_null()).unwrap_or(json!(-1))
}

fn har_entry(ex: &Value) -> Value {
    let duration = ex["durationMs"].as_f64().unwrap_or(0.0);
    let wait = ex["ttfbMs"].as_f64().unwrap_or(duration);
    let req_body = &ex["requestBody"];
    let res_body = &ex["responseBody"];
    let mut request = json!({
        "method": ex["method"], "url": ex["url"], "httpVersion": "HTTP/1.1",
        "headers": headers(&ex["requestHeaders"]),
        "queryString": query(s(&ex["url"])).into_iter().map(|(name, value)| json!({"name": name, "value": value})).collect::<Vec<_>>(),
        "cookies": [], "headersSize": -1, "bodySize": size(req_body),
    });
    if let Some(text) = req_body.get("text").and_then(Value::as_str) {
        request["postData"] = json!({"mimeType": req_body["contentType"].as_str().unwrap_or(""), "text": text});
    }
    let mut content = json!({"size": size(res_body), "mimeType": res_body["contentType"].as_str().unwrap_or("")});
    if let Some(text) = res_body.get("text").and_then(Value::as_str) {
        content["text"] = json!(text);
    }
    if res_body["truncated"] == true {
        content["comment"] = json!("truncated");
    }
    json!({
        "startedDateTime": iso(ex["startTime"].as_f64().unwrap_or(0.0)),
        "time": duration,
        "request": request,
        "response": {
            "status": ex["status"].as_u64().unwrap_or(0), "statusText": "", "httpVersion": "HTTP/1.1",
            "headers": headers(&ex["responseHeaders"]), "cookies": [], "content": content,
            "redirectURL": "", "headersSize": -1, "bodySize": size(res_body),
        },
        "cache": {},
        "timings": {"send": 0, "wait": wait, "receive": (duration - wait).max(0.0)},
        "_direction": ex["direction"], "_client": ex["client"], "_error": ex["error"],
    })
}

/// `toHar`: the finished exchanges (pending ones are left out).
pub fn to_har(exchanges: &[&Value], version: &str) -> Value {
    json!({
        "log": {
            "version": "1.2",
            "creator": {"name": "Run Configuration Manager", "version": version},
            "pages": [],
            "entries": exchanges.iter().filter(|x| x["state"] != "pending").map(|x| har_entry(x)).collect::<Vec<_>>(),
        }
    })
}

fn quote(v: &str) -> String {
    format!("'{}'", v.replace('\'', "'\\''"))
}

/// `toCurl`.
pub fn to_curl(ex: &Value) -> String {
    // Inbound methods come verbatim from the request line: quoted like everything else.
    let mut parts = vec![format!("curl -X {} {}", quote(s(&ex["method"])), quote(s(&ex["url"])))];
    for (name, value) in pairs(&ex["requestHeaders"]) {
        if name.eq_ignore_ascii_case("host") || name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        parts.push(format!("-H {}", quote(&format!("{name}: {value}"))));
    }
    let body = &ex["requestBody"];
    if let Some(text) = body.get("text").and_then(Value::as_str) {
        parts.push(format!("--data-raw {}", quote(text)));
    }
    let command = parts.join(" \\\n  ");
    let reason = if body["truncated"] == true { Some("truncated".to_string()) } else { body["skipped"].as_str().map(str::to_string) };
    match reason {
        Some(r) => format!("{command}\n# body omitted ({r})"),
        None => command,
    }
}
