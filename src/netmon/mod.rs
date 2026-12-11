//! Run with Network Monitor (port of `NetworkMonitoringService.ts`, the extension half of
//! `NetworkMonitorPanel.ts` and the `⇅ N req` row description of the tree provider).
//!
//! A network-monitored Spring Boot run gets the VS Code extension's network agent
//! (`rcm-network-agent.jar`, source in `network-agent/`) in its application JVM:
//! `-javaagent:<jar>=port=<port>,id=<config id>,mask=1`, through the same channels as the JDWP agent
//! ([`crate::launch::Variant`]). The agent records the HTTP exchanges the app serves and makes and
//! sends them as NDJSON (`hello`, `config`, `start`, `end`, `body`, `stats`) to a loopback port.
//!
//! VS Code listens on that port itself; a plugin cannot. The plugin therefore starts a tiny relay
//! (`rcm-net-relay.jar`, source in `net-relay/`) behind a `host::start` handle: it listens on
//! `127.0.0.1:<port>` and prints every line it receives, tagged with its connection
//! (`<conn>\t<line>`, `<conn>\t!open`, `<conn>\t!close`). The plugin reads it on a timer, binds the
//! connection whose `hello` names the run's configuration (others are closed), and keeps the
//! exchanges with the limits of the extension (1000 exchanges, body text up to a budget). The agent
//! reconnects by itself, so a relay that died (or a plugin reload) is started again on the same port.
//! The Network tool window ([`view`]) shows the data.

pub mod export;
pub mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use openidea_plugin::host::{self, Command};
use openidea_plugin::{LogLevel, Project};
use serde_json::{json, Value};

use crate::model::RunConfig;
use crate::monitor::Agent;
use crate::runs::state::{now_ms, RunState};
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::VarCtx;

/// The poll timer.
pub const POLL_TIMER: &str = "netmon-poll";
const POLL_MS: u32 = 500;
/// Exchanges kept per run (the oldest go first).
pub(crate) const MAX_EXCHANGES: usize = 1000;
/// Body text kept per run; beyond it the oldest bodies lose their text (`evicted`).
pub(crate) const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// Relay output read per run and tick (1 MiB per read).
const MAX_READS: usize = 16;
/// A relay that ended is started again at most this often.
const RETRY_EVERY_MS: u64 = 3_000;

const AGENT_JAR: &[u8] = include_bytes!("../../assets/rcm-network-agent.jar");
const RELAY_JAR: &[u8] = include_bytes!("../../assets/rcm-net-relay.jar");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Live,
    Lost,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Connecting => "connecting",
            Status::Live => "live",
            Status::Lost => "lost",
        }
    }
}

/// The network monitoring of one run.
pub struct Entry {
    pub root: String,
    pub config_id: String,
    pub name: String,
    pub port: u16,
    java: String,
    pub start_ms: u64,
    pub status: Status,
    relay: Option<Box<dyn Agent>>,
    last_spawn_ms: u64,
    buf: String,
    /// The relay connection of the run's agent (after its `hello`).
    bound: Option<u64>,
    hello: Option<Value>,
    config: Option<Value>,
    order: VecDeque<String>,
    exchanges: HashMap<String, Value>,
    pub dropped: u64,
    pub total_seen: u64,
    body_bytes: usize,
    pub last_error: Option<String>,
    /// For the view: exchanges changed / removed since the last post, and whether the rest changed.
    dirty: HashSet<String>,
    removed: Vec<String>,
    meta_dirty: bool,
    /// The view must start over (after Clear).
    reset: bool,
}

thread_local! {
    static ENTRIES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

fn with_entries<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    ENTRIES.with(|e| f(&mut e.borrow_mut()))
}

pub(crate) fn with_entry<R>(root: &str, config_id: &str, f: impl FnOnce(&mut Entry) -> R) -> Option<R> {
    with_entries(|es| es.iter_mut().find(|e| e.root == root && e.config_id == config_id).map(f))
}

/// `buildNetworkAgentArg`: the `-javaagent` option of the run of `config_id` sending to `port`.
pub fn agent_arg(config_id: &str, port: u16) -> Result<String, String> {
    if config_id.is_empty() || !config_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("The network monitor needs a configuration id of letters, digits, '-' and '_'.".into());
    }
    let jar = jar_path("rcm-network-agent", AGENT_JAR)?;
    Ok(format!("-javaagent:{jar}=port={port},id={config_id},mask=1"))
}

/// `name-<hash>.jar` in the plugin's data folder (written on first use).
fn jar_path(name: &str, bytes: &[u8]) -> Result<String, String> {
    let dir = host::fs::plugin_dir().map_err(|e| e.to_string())?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let hash = crate::util::hash::fnv1a64_hex(&format!("{}:{}", bytes.len(), bytes.iter().step_by(4096).map(|b| *b as u32).sum::<u32>()));
    let path = format!("{dir}{sep}{name}-{}.jar", &hash[..8.min(hash.len())]);
    if host::fs::stat(&path).is_err() {
        host::fs::write_bytes(&path, bytes).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(path)
}

/// The relay's script: the configuration's `java` (else `$JAVA_HOME/bin/java`, else `java`).
pub fn relay_script(p: Platform, java: &str, jar: &str, port: u16) -> String {
    let jar_q = Word::lit(jar).render(p);
    if p.is_windows() {
        let j = if java.is_empty() { "$j = 'java'; if ($env:JAVA_HOME) { $j = Join-Path $env:JAVA_HOME 'bin\\java.exe' }".to_string() } else { format!("$j = {java}") };
        format!("{j}; & $j -jar {jar_q} {port}")
    } else {
        let j = if java.is_empty() { "j=java; [ -n \"${JAVA_HOME:-}\" ] && j=\"$JAVA_HOME/bin/java\"".to_string() } else { format!("j={java}") };
        format!("{j}; exec \"$j\" -jar {jar_q} {port}")
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: the relays started, by script; `Some` makes `spawn` return it.
    pub static TEST_RELAY: RefCell<Option<Box<dyn Fn(&str) -> Box<dyn Agent>>>> = const { RefCell::new(None) };
}

fn spawn(project: &Project, script: &str) -> Result<Box<dyn Agent>, String> {
    #[cfg(test)]
    {
        if let Some(a) = TEST_RELAY.with(|t| t.borrow().as_ref().map(|f| f(script))) {
            return Ok(a);
        }
    }
    let p = platform::current();
    let cmd = Command::new(p.shell_program()).args(p.probe_args(script));
    host::start(&cmd, Some(project)).map(|c| Box::new(c) as Box<dyn Agent>).map_err(|e| e.to_string())
}

/// Starts the network monitoring of the run of `cfg` in `root` on relay `port` (replacing an
/// earlier one); the relay is started right away, before the application sends.
pub fn attach(root: &str, cfg: &RunConfig, port: u16) {
    let p = platform::current();
    let jdk = cfg.opt_str("jdkPath");
    let java = if jdk.trim().is_empty() {
        String::new()
    } else {
        let vars = VarCtx { workspace_folder: root.to_string(), cwd: root.to_string(), platform: p };
        crate::adapters::java_shared::java_program(jdk, &vars).render(p)
    };
    detach(root, cfg.id());
    with_entries(|es| {
        es.push(Entry {
            root: root.to_string(),
            config_id: cfg.id().to_string(),
            name: cfg.name().to_string(),
            port,
            java,
            start_ms: now_ms(),
            status: Status::Connecting,
            relay: None,
            last_spawn_ms: 0,
            buf: String::new(),
            bound: None,
            hello: None,
            config: None,
            order: VecDeque::new(),
            exchanges: HashMap::new(),
            dropped: 0,
            total_seen: 0,
            body_bytes: 0,
            last_error: None,
            dirty: HashSet::new(),
            removed: Vec::new(),
            meta_dirty: true,
            reset: true,
        })
    });
    host::log(LogLevel::Info, &format!("netmon: \"{}\" on relay port {port}", cfg.name()));
    if let Some(project) = crate::launch::scripts::project_for(root) {
        with_entry(root, cfg.id(), |e| ensure_relay(e, &project));
    }
    schedule();
    view::monitoring_started(root, cfg.id());
}

/// Stops the network monitoring of `config_id` (its relay ends; the agent gives up later).
pub fn detach(root: &str, config_id: &str) {
    let gone = with_entries(|es| {
        let i = es.iter().position(|e| e.root == root && e.config_id == config_id)?;
        Some(es.remove(i))
    });
    if let Some(e) = gone {
        if let Some(r) = &e.relay {
            r.kill();
        }
        view::monitoring_ended(&e.root, &e.config_id);
    }
}

pub fn is_monitored(root: &str, config_id: &str) -> bool {
    with_entries(|es| es.iter().any(|e| e.root == root && e.config_id == config_id))
}

/// `⇅ N req[, M err]` for the tree row.
pub fn summary(root: &str, config_id: &str) -> Option<String> {
    with_entries(|es| {
        let e = es.iter().find(|e| e.root == root && e.config_id == config_id)?;
        let errors = e.exchanges.values().filter(|x| is_error(x)).count();
        let err = if errors > 0 { format!(", {errors} err") } else { String::new() };
        Some(format!("\u{21c5} {} req{err}", e.exchanges.len()))
    })
}

fn is_error(x: &Value) -> bool {
    x["state"] == "error" || x["status"].as_u64().is_some_and(|s| s >= 400)
}

/// The network-monitored runs of `root`: id and name.
pub fn monitored(root: &str) -> Vec<(String, String)> {
    with_entries(|es| es.iter().filter(|e| e.root == root).map(|e| (e.config_id.clone(), e.name.clone())).collect())
}

fn schedule() {
    if let Err(e) = host::schedule(POLL_TIMER, POLL_MS) {
        host::log(LogLevel::Warn, &format!("netmon poll timer: {e}"));
    }
}

/// Starts the relay of `e` when it has none (at most every few seconds).
fn ensure_relay(e: &mut Entry, project: &Project) {
    if e.relay.is_some() || now_ms().saturating_sub(e.last_spawn_ms) < RETRY_EVERY_MS {
        return;
    }
    e.last_spawn_ms = now_ms();
    let started = jar_path("rcm-net-relay", RELAY_JAR).and_then(|jar| spawn(project, &relay_script(platform::current(), &e.java, &jar, e.port)));
    match started {
        Ok(r) => e.relay = Some(r),
        Err(err) => {
            host::log(LogLevel::Warn, &format!("netmon[{}] relay not started: {err}", e.config_id));
            e.last_error = Some(format!("The network monitor's receiver could not be started: {err}"));
            e.meta_dirty = true;
        }
    }
}

// ---- the relay's lines and the agent's messages (`onConnection` / `applyMessage`) ----

fn body_len(b: &Value) -> usize {
    b.get("text").and_then(Value::as_str).map_or(0, str::len)
}

fn bodies_len(x: &Value) -> usize {
    body_len(&x["requestBody"]) + body_len(&x["responseBody"])
}

/// One line of the relay.
pub(crate) fn relay_line(e: &mut Entry, line: &str) {
    if let Some(rest) = line.strip_prefix('!') {
        if let Some(msg) = rest.strip_prefix("error ") {
            e.last_error = Some(format!("The network monitor's receiver could not listen on 127.0.0.1:{}: {msg}", e.port));
            e.meta_dirty = true;
        }
        return;
    }
    let Some((conn, text)) = line.split_once('\t') else { return };
    let Ok(conn) = conn.parse::<u64>() else { return };
    match text {
        "!open" => {}
        "!close" => {
            if e.bound == Some(conn) {
                e.bound = None;
                e.status = Status::Lost;
                e.meta_dirty = true;
            }
        }
        _ => {
            let Ok(msg) = serde_json::from_str::<Value>(text) else { return };
            if e.bound == Some(conn) {
                apply(e, msg);
                return;
            }
            // Not bound: only the `hello` of this run's agent binds, while no other agent is live.
            let ok = msg["type"] == "hello" && msg["id"] == e.config_id.as_str() && (e.bound.is_none() || e.status != Status::Live);
            if !ok {
                close_conn(e, conn);
                return;
            }
            if let Some(old) = e.bound.replace(conn) {
                close_conn(e, old);
            }
            e.hello = Some(msg);
            e.status = Status::Live;
            e.last_error = None;
            e.meta_dirty = true;
        }
    }
}

fn close_conn(e: &Entry, conn: u64) {
    if let Some(r) = &e.relay {
        let _ = r.write(&format!("close {conn}\n"));
    }
}

/// `applyMessage`.
pub(crate) fn apply(e: &mut Entry, msg: Value) {
    match msg["type"].as_str().unwrap_or("") {
        "start" => {
            let Some(x) = msg["x"].as_str().map(str::to_string) else { return };
            if let Some(old) = e.exchanges.remove(&x) {
                e.body_bytes -= bodies_len(&old);
                e.order.retain(|o| o != &x);
            }
            let ex = json!({
                "id": x, "parentId": msg["parentId"], "direction": msg["direction"], "client": msg["client"],
                "method": msg["method"], "url": msg["url"], "startTime": msg["startTime"], "thread": msg["thread"],
                "requestHeaders": msg.get("requestHeaders").cloned().unwrap_or_else(|| json!([])), "responseHeaders": [],
                "status": null, "error": null, "durationMs": null, "ttfbMs": null, "requestBody": null, "responseBody": null,
                "remoteAddress": null, "timeouts": msg.get("timeouts").cloned().unwrap_or(Value::Null), "state": "pending",
            });
            e.order.push_back(x.clone());
            e.exchanges.insert(x.clone(), ex);
            e.dirty.insert(x);
            e.total_seen += 1;
        }
        "end" => {
            let Some(x) = msg["x"].as_str() else { return };
            let Some(ex) = e.exchanges.get_mut(x) else { return };
            e.body_bytes -= bodies_len(ex);
            for k in ["status", "error", "durationMs", "ttfbMs", "responseHeaders", "remoteAddress"] {
                ex[k] = msg.get(k).cloned().unwrap_or(Value::Null);
            }
            if ex["responseHeaders"].is_null() {
                ex["responseHeaders"] = json!([]);
            }
            for k in ["requestBody", "responseBody", "timeouts"] {
                if msg.get(k).is_some_and(|v| !v.is_null()) {
                    ex[k] = msg[k].clone();
                }
            }
            ex["state"] = json!(if msg["error"].is_null() { "complete" } else { "error" });
            e.body_bytes += bodies_len(ex);
            e.dirty.insert(x.to_string());
        }
        "body" => {
            let Some(x) = msg["x"].as_str() else { return };
            let Some(ex) = e.exchanges.get_mut(x) else { return };
            let key = if msg["which"] == "request" { "requestBody" } else { "responseBody" };
            e.body_bytes = e.body_bytes + body_len(&msg["body"]) - body_len(&ex[key]);
            ex[key] = msg["body"].clone();
            e.dirty.insert(x.to_string());
        }
        "config" => {
            e.config = Some(msg);
            e.meta_dirty = true;
        }
        "stats" => {
            e.dropped = msg["dropped"].as_u64().unwrap_or(e.dropped);
            e.meta_dirty = true;
        }
        _ => return,
    }
    enforce_limits(e);
    e.meta_dirty = true;
}

/// `enforceLimits`: body text over the budget goes from the oldest exchanges first, then
/// exchanges over the count.
fn enforce_limits(e: &mut Entry) {
    if e.body_bytes > MAX_BODY_BYTES {
        for id in e.order.iter() {
            if e.body_bytes <= MAX_BODY_BYTES {
                break;
            }
            let Some(ex) = e.exchanges.get_mut(id) else { continue };
            for key in ["requestBody", "responseBody"] {
                let n = body_len(&ex[key]);
                if n > 0 && e.body_bytes > MAX_BODY_BYTES {
                    e.body_bytes -= n;
                    ex[key]["text"] = Value::Null;
                    ex[key]["evicted"] = json!(true);
                    e.dirty.insert(id.clone());
                }
            }
        }
    }
    while e.order.len() > MAX_EXCHANGES {
        let Some(id) = e.order.pop_front() else { break };
        if let Some(old) = e.exchanges.remove(&id) {
            e.body_bytes -= bodies_len(&old);
        }
        e.dirty.remove(&id);
        e.removed.push(id);
    }
}

/// Empties the list (`clear`): new traffic keeps coming.
pub fn clear(root: &str, config_id: &str) {
    with_entry(root, config_id, |e| {
        e.exchanges.clear();
        e.order.clear();
        e.body_bytes = 0;
        e.dirty.clear();
        e.removed.clear();
        e.reset = true;
        e.meta_dirty = true;
    });
}

// ---- reading ----

fn run_up(e: &Entry) -> bool {
    RunState::load(&e.root).get(&e.config_id).is_some_and(|r| r.is_up() && r.net_port == Some(e.port))
}

/// Reads the relay of `e` (and starts one where needed).
fn poll_entry(e: &mut Entry, project: Option<&Project>) {
    for _ in 0..MAX_READS {
        let Some(relay) = &e.relay else { break };
        match relay.poll() {
            Ok(chunk) => {
                let more = chunk.stdout.len() >= 256 * 1024;
                e.buf.push_str(&chunk.stdout);
                if !chunk.stderr.trim().is_empty() {
                    host::log(LogLevel::Debug, &format!("netmon[{}] relay: {}", e.config_id, chunk.stderr.trim()));
                }
                while let Some(i) = e.buf.find('\n') {
                    let line: String = e.buf.drain(..=i).collect();
                    let line = line.trim_end_matches(['\n', '\r']);
                    if !line.is_empty() {
                        relay_line(e, line);
                    }
                }
                if chunk.status.is_some() {
                    e.relay = None;
                    e.buf.clear();
                    e.bound = None;
                    if e.status == Status::Live {
                        e.status = Status::Lost;
                    }
                    e.meta_dirty = true;
                    break;
                }
                if !more {
                    break;
                }
            }
            Err(err) => {
                e.relay = None;
                e.bound = None;
                e.last_error = Some(err.to_string());
                e.meta_dirty = true;
                break;
            }
        }
    }
    if let Some(project) = project {
        ensure_relay(e, project);
    }
}

/// The poll timer: reads every relay, drops the monitoring of ended runs, tells the Network view
/// and the tree.
pub fn on_timer() {
    let ids: Vec<(String, String)> = with_entries(|es| es.iter().map(|e| (e.root.clone(), e.config_id.clone())).collect());
    let mut roots_changed: Vec<String> = Vec::new();
    for (root, id) in ids {
        let up = with_entry(&root, &id, |e| run_up(e)).unwrap_or(false);
        if !up {
            detach(&root, &id);
            roots_changed.push(root);
            continue;
        }
        let project = crate::launch::scripts::project_for(&root);
        let changed = with_entry(&root, &id, |e| {
            let before = (e.exchanges.len(), e.status);
            poll_entry(e, project.as_ref());
            before != (e.exchanges.len(), e.status)
        })
        .unwrap_or(false);
        view::post_updates(&root, &id);
        if changed {
            roots_changed.push(root);
        }
    }
    roots_changed.sort();
    roots_changed.dedup();
    for root in roots_changed {
        if let Some(p) = crate::launch::scripts::project_for(&root) {
            crate::view::push_tree(&p);
        }
    }
    if with_entries(|es| !es.is_empty()) {
        schedule();
    }
}

// ---- what the view gets ----

/// The page's `status`: `stopped` never shows (a stopped run has no entry).
pub(crate) fn meta(e: &Entry) -> Value {
    json!({
        "status": e.status.as_str(), "hello": e.hello, "config": e.config, "dropped": e.dropped,
        "totalSeen": e.total_seen, "error": e.last_error, "port": e.port,
    })
}

/// `toListSnapshot`: an exchange without body text (`textOmitted`), for the request list.
pub(crate) fn stripped(x: &Value) -> Value {
    let mut x = x.clone();
    for key in ["requestBody", "responseBody"] {
        if x[key]["text"].is_string() {
            x[key]["text"] = Value::Null;
            x[key]["textOmitted"] = json!(true);
        }
    }
    x
}

/// The exchanges of `e`, oldest first.
pub(crate) fn ordered(e: &Entry) -> Vec<&Value> {
    e.order.iter().filter_map(|id| e.exchanges.get(id)).collect()
}

/// The full exchange `exchange_id` of `config_id` (bodies included).
pub fn exchange(root: &str, config_id: &str, exchange_id: &str) -> Option<Value> {
    with_entry(root, config_id, |e| e.exchanges.get(exchange_id).cloned()).flatten()
}

/// Resumes after a plugin reload: the relays of the old instance are gone, but the runs may be
/// up and their agents keep reconnecting to the same port.
pub fn on_activate() {
    for p in host::projects().unwrap_or_default() {
        let Ok(root) = p.root() else { continue };
        let st = RunState::load(&root);
        let file = match crate::store::ConfigStore::load(&p) {
            crate::store::Loaded::Ok(f) | crate::store::Loaded::Broken { last_good: Some(f), .. } => f,
            _ => continue,
        };
        for cfg in file.configs().0 {
            if let Some(port) = st.get(cfg.id()).filter(|r| r.is_up()).and_then(|r| r.net_port) {
                if !is_monitored(&root, cfg.id()) {
                    attach(&root, &cfg, port);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
