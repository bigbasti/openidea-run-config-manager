//! Run with Monitoring (port of `MonitoringService.ts`, the JVM half of `MonitorPanel.ts` and the
//! monitor row description of the tree provider).
//!
//! A monitored run opens JMX on a free loopback port (the script's start-time branch,
//! [`crate::launch::Variant`]). The bundled `rcm-monitor.jar` (from the VS Code extension, source
//! in `monitor-agent/`) connects to it and prints one JSON document per line: metrics every second,
//! a class histogram, threads, GC events, Spring Boot actuator data. It takes commands on stdin
//! (`dump <path>`, `thread-dump <tid>`, `set-log-level <name> <level>`, `set-actuator-url <url>`,
//! `histogram-pause` / `histogram-resume`).
//!
//! The plugin runs the agent behind a `host::start` handle and reads it on a one-second timer. The
//! agent gives up when JMX does not answer within 10 s (a Gradle or Quarkus build can take longer),
//! so it is started again every few seconds until it connects, as long as the run is up. When the
//! run ends the agent is stopped. The Monitor tool window ([`view`]) shows the data.
//!
//! Not ported: monitoring npm runs (its Node agent dials back to a TCP server in the extension; a
//! plugin cannot listen). The Network Monitor is [`crate::netmon`].

pub mod view;

use std::cell::RefCell;
use std::collections::VecDeque;

use openidea_plugin::host::{self, Chunk, Command};
use openidea_plugin::{Error, LogLevel, Project};
use serde_json::{json, Value};

use crate::model::RunConfig;
use crate::runs::state::{now_ms, RunState};
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;
use crate::vars::VarCtx;

/// The poll timer.
pub const POLL_TIMER: &str = "monitor-poll";
const POLL_MS: u32 = 1000;
/// Metrics ticks kept (one per second).
const HISTORY_CAP: usize = 60;
const GC_RETENTION_MS: u64 = 60_000;
/// A new agent after the last one gave up (JMX not up yet), at most this often.
const RETRY_EVERY_MS: u64 = 4_000;
/// No connection after this long: the view says so (the agent keeps being retried while the run is up).
const SLOW_CONNECT_MS: u64 = 120_000;

const AGENT_JAR: &[u8] = include_bytes!("../../assets/rcm-monitor.jar");

/// A running agent (a `host::Child`, or a scripted one in tests).
pub trait Agent {
    fn poll(&self) -> Result<Chunk, Error>;
    fn write(&self, text: &str) -> Result<(), Error>;
    fn kill(&self);
}

impl Agent for host::Child {
    fn poll(&self) -> Result<Chunk, Error> {
        host::Child::poll(self, 256 * 1024)
    }
    fn write(&self, text: &str) -> Result<(), Error> {
        host::Child::write(self, text)
    }
    fn kill(&self) {
        let _ = host::Child::close_stdin(self);
        let _ = host::Child::kill(self);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Live,
    Lost,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Connecting => "connecting",
            Status::Live => "live",
            Status::Lost => "lost",
        }
    }
}

/// The monitoring of one run.
pub struct Entry {
    pub root: String,
    pub config_id: String,
    pub name: String,
    pub port: u16,
    app_port: Option<u16>,
    /// The `java` of the configuration's JDK (a rendered command word), empty for `java` / `JAVA_HOME`.
    java: String,
    pub own_package: String,
    pub start_ms: u64,
    pub status: Status,
    agent: Option<Box<dyn Agent>>,
    last_spawn_ms: u64,
    buf: String,
    pub history: VecDeque<Value>,
    histogram: Option<Value>,
    gc: Vec<Value>,
    threads: Option<Value>,
    actuator: Option<Value>,
    runtime: Option<Value>,
    pub last_error: Option<String>,
}

thread_local! {
    static ENTRIES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

fn with_entries<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    ENTRIES.with(|e| f(&mut e.borrow_mut()))
}

/// A free loopback port for JMX: random in 40000-59999, not listening now and not one the
/// configuration binds itself.
pub fn free_port(project: &Project, cfg: &RunConfig) -> u16 {
    let busy: Vec<u16> = crate::ports::scan(project).unwrap_or_default().into_iter().map(|e| e.port).collect();
    let own = crate::ports::declared_ports(cfg);
    let seed = crate::util::hash::fnv1a64_hex(&crate::runs::state::new_nonce());
    let mut n = u64::from_str_radix(&seed[..12.min(seed.len())], 16).unwrap_or(now_ms());
    for _ in 0..64 {
        let port = 40000 + (n % 20000) as u16;
        if !busy.contains(&port) && !own.contains(&port) {
            return port;
        }
        n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 7;
    }
    40000 + (now_ms() % 20000) as u16
}

/// `ownPackagePrefix`: the first three segments of the main class (`de.acme.shop.App` →
/// `de.acme.shop`), for the histogram's "only my classes"; empty when unknown.
pub fn own_package(cfg: &RunConfig) -> String {
    if !matches!(cfg.kind(), "spring-boot" | "java") {
        return String::new();
    }
    let segs: Vec<&str> = cfg.opt_str("mainClass").split('.').collect();
    if segs.len() < 3 {
        return String::new();
    }
    segs[..3].join(".")
}

fn app_port(cfg: &RunConfig) -> Option<u16> {
    cfg.port().or_else(|| if cfg.kind() == "tomcat" { cfg.opt_u32("httpPort").and_then(|p| u16::try_from(p).ok()) } else { None })
}

/// Starts monitoring the run of `cfg` in `root` on JMX `port` (replacing an earlier one).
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
            app_port: app_port(cfg),
            java,
            own_package: own_package(cfg),
            start_ms: now_ms(),
            status: Status::Connecting,
            agent: None,
            last_spawn_ms: 0,
            buf: String::new(),
            history: VecDeque::new(),
            histogram: None,
            gc: Vec::new(),
            threads: None,
            actuator: None,
            runtime: None,
            last_error: None,
        })
    });
    host::log(LogLevel::Info, &format!("monitor: \"{}\" on JMX port {port}", cfg.name()));
    schedule();
    view::monitoring_started(root, cfg.id());
}

/// Stops monitoring `config_id` of `root` (its agent ends).
pub fn detach(root: &str, config_id: &str) {
    let gone = with_entries(|es| {
        let i = es.iter().position(|e| e.root == root && e.config_id == config_id)?;
        Some(es.remove(i))
    });
    if let Some(e) = gone {
        if let Some(a) = &e.agent {
            a.kill();
        }
        view::monitoring_ended(&e.root, &e.config_id);
    }
}

pub fn is_monitored(root: &str, config_id: &str) -> bool {
    with_entries(|es| es.iter().any(|e| e.root == root && e.config_id == config_id))
}

/// `heap MB  cpu%` of the last tick, for the tree row.
pub fn summary(root: &str, config_id: &str) -> Option<String> {
    with_entries(|es| {
        let e = es.iter().find(|e| e.root == root && e.config_id == config_id)?;
        let last = e.history.back()?;
        let heap = last.get("heapUsed")?.as_f64()? / (1024.0 * 1024.0);
        let cpu = last.get("cpuLoad").and_then(Value::as_f64).unwrap_or(0.0) * 100.0;
        Some(format!("{heap:.0} MB  {cpu:.1}%"))
    })
}

fn schedule() {
    if let Err(e) = host::schedule(POLL_TIMER, POLL_MS) {
        host::log(LogLevel::Warn, &format!("monitor poll timer: {e}"));
    }
}

/// The agent's script: the configuration's `java` (else `$JAVA_HOME/bin/java`, else `java`).
pub fn agent_script(p: Platform, java: &str, jar: &str, port: u16, app_port: Option<u16>) -> String {
    let jar_q = Word::lit(jar).render(p);
    let app = app_port.map(|a| format!(" --app-port={a}")).unwrap_or_default();
    if p.is_windows() {
        let j = if java.is_empty() { "$j = 'java'; if ($env:JAVA_HOME) { $j = Join-Path $env:JAVA_HOME 'bin\\java.exe' }".to_string() } else { format!("$j = {java}") };
        format!("{j}; & $j -jar {jar_q} {port}{app}")
    } else {
        let j = if java.is_empty() { "j=java; [ -n \"${JAVA_HOME:-}\" ] && j=\"$JAVA_HOME/bin/java\"".to_string() } else { format!("j={java}") };
        format!("{j}; exec \"$j\" -jar {jar_q} {port}{app}")
    }
}

/// The agent jar in the plugin's data folder (written on first use).
fn jar_path() -> Result<String, String> {
    let dir = host::fs::plugin_dir().map_err(|e| e.to_string())?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let hash = crate::util::hash::fnv1a64_hex(&format!("{}", AGENT_JAR.len()));
    let path = format!("{dir}{sep}rcm-monitor-{}.jar", &hash[..8.min(hash.len())]);
    if host::fs::stat(&path).is_err() {
        host::fs::write_bytes(&path, AGENT_JAR).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(path)
}

#[cfg(test)]
thread_local! {
    /// Tests: the agents started, by script; `Some` makes `spawn` return it.
    pub static TEST_AGENT: RefCell<Option<Box<dyn Fn(&str) -> Box<dyn Agent>>>> = const { RefCell::new(None) };
}

fn spawn(project: &Project, script: &str) -> Result<Box<dyn Agent>, String> {
    #[cfg(test)]
    {
        if let Some(a) = TEST_AGENT.with(|t| t.borrow().as_ref().map(|f| f(script))) {
            return Ok(a);
        }
    }
    let p = platform::current();
    let cmd = Command::new(p.shell_program()).args(p.probe_args(script));
    host::start(&cmd, Some(project)).map(|c| Box::new(c) as Box<dyn Agent>).map_err(|e| e.to_string())
}

/// The page message of one agent line, after it updated `e` (`applyMessage`). `None`: nothing
/// to show (a bad line).
fn apply(e: &mut Entry, msg: Value) -> Option<Value> {
    let id = e.config_id.clone();
    let kind = msg.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    Some(match kind.as_str() {
        "metrics" => {
            e.status = Status::Live;
            e.last_error = None;
            e.history.push_back(msg.clone());
            while e.history.len() > HISTORY_CAP {
                e.history.pop_front();
            }
            json!({"cmd": "monitor.tick", "configId": id, "metrics": msg, "startTime": e.start_ms})
        }
        "histogram" => {
            e.histogram = Some(msg.clone());
            json!({"cmd": "monitor.histogram", "configId": id, "histogram": msg})
        }
        "gc" => {
            let cutoff = now_ms().saturating_sub(GC_RETENTION_MS);
            e.gc.push(msg.clone());
            e.gc.retain(|g| g.get("t").and_then(Value::as_u64).unwrap_or(u64::MAX) >= cutoff);
            json!({"cmd": "monitor.gc", "configId": id, "gc": msg})
        }
        "threads" => {
            e.threads = Some(msg.clone());
            json!({"cmd": "monitor.threads", "configId": id, "threads": msg})
        }
        "actuator" => {
            // env and info come every 60 s only: keep the last ones in between.
            let mut msg = msg;
            if let (Some(prev), true) = (&e.actuator, msg.get("available").and_then(Value::as_bool) == Some(true)) {
                for k in ["env", "info"] {
                    if msg.get(k).is_none() {
                        if let Some(v) = prev.get(k) {
                            msg[k] = v.clone();
                        }
                    }
                }
            }
            e.actuator = Some(msg.clone());
            json!({"cmd": "monitor.actuator", "configId": id, "actuator": msg})
        }
        "runtime" => {
            e.runtime = Some(msg.clone());
            json!({"cmd": "monitor.runtime", "configId": id, "runtime": msg})
        }
        "threadDump" => json!({"cmd": "monitor.threadDump", "configId": id, "dump": msg}),
        "logLevelChanged" => json!({
            "cmd": "monitor.logLevelChanged", "configId": id, "name": msg.get("name"), "level": msg.get("level"),
            "ok": msg.get("ok").and_then(Value::as_bool).unwrap_or(false), "errorMessage": msg.get("errorMessage"),
        }),
        "dumpComplete" => {
            let path = msg.get("path").and_then(Value::as_str).unwrap_or("");
            host::notify(openidea_plugin::NotificationLevel::Info, "Monitor", &format!("Heap dump written to {path}"));
            json!({"cmd": "monitor.dumpComplete", "configId": id, "path": path})
        }
        "error" => {
            let text = msg.get("message").and_then(Value::as_str).unwrap_or("agent error").to_string();
            host::log(LogLevel::Info, &format!("monitor[{id}] agent: {text}"));
            if e.status == Status::Live {
                e.status = Status::Lost;
            }
            e.last_error = Some(text.clone());
            json!({"cmd": "monitor.error", "configId": id, "message": text})
        }
        _ => return None,
    })
}

/// Splits complete lines off `e.buf` and applies them; the page messages they make.
fn drain_lines(e: &mut Entry) -> Vec<Value> {
    let mut out = Vec::new();
    while let Some(i) = e.buf.find('\n') {
        let line: String = e.buf.drain(..=i).collect();
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(msg) => out.extend(apply(e, msg)),
            Err(_) => host::log(LogLevel::Debug, &format!("monitor[{}] bad line: {}", e.config_id, line.chars().take(200).collect::<String>())),
        }
    }
    out
}

/// Whether the run of `e` is still up with this monitoring.
fn run_up(e: &Entry) -> bool {
    RunState::load(&e.root).get(&e.config_id).is_some_and(|r| r.is_up() && r.monitor_port == Some(e.port))
}

/// The poll timer: reads every agent, starts one again where needed, drops the monitoring of
/// ended runs, and tells the Monitor view and the tree.
pub fn on_timer() {
    let ids: Vec<(String, String)> = with_entries(|es| es.iter().map(|e| (e.root.clone(), e.config_id.clone())).collect());
    let mut roots_changed: Vec<String> = Vec::new();
    for (root, id) in ids {
        let up = with_entries(|es| es.iter().find(|e| e.root == root && e.config_id == id).map(run_up)).unwrap_or(false);
        if !up {
            detach(&root, &id);
            roots_changed.push(root);
            continue;
        }
        let project = crate::launch::scripts::project_for(&root);
        let (messages, ticked) = with_entries(|es| {
            let Some(e) = es.iter_mut().find(|e| e.root == root && e.config_id == id) else { return (Vec::new(), false) };
            poll_entry(e, project.as_ref())
        });
        view::post_all(&root, &id, messages);
        if ticked {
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

/// One poll of `e`: its agent's new lines (and whether a metrics tick came), a new agent when
/// the last one ended.
fn poll_entry(e: &mut Entry, project: Option<&Project>) -> (Vec<Value>, bool) {
    let mut out = Vec::new();
    if let Some(agent) = &e.agent {
        match agent.poll() {
            Ok(chunk) => {
                e.buf.push_str(&chunk.stdout);
                if !chunk.stderr.trim().is_empty() {
                    host::log(LogLevel::Debug, &format!("monitor[{}] stderr: {}", e.config_id, chunk.stderr.trim()));
                }
                out.extend(drain_lines(e));
                if chunk.status.is_some() {
                    e.agent = None;
                    e.buf.clear();
                    if e.status == Status::Live {
                        e.status = Status::Lost;
                    }
                }
            }
            Err(err) => {
                e.agent = None;
                e.last_error = Some(err.to_string());
            }
        }
    }
    if e.agent.is_none() && now_ms().saturating_sub(e.last_spawn_ms) >= RETRY_EVERY_MS {
        if let Some(project) = project {
            e.last_spawn_ms = now_ms();
            let started = jar_path().and_then(|jar| spawn(project, &agent_script(platform::current(), &e.java, &jar, e.port, e.app_port)));
            match started {
                Ok(a) => {
                    e.agent = Some(a);
                    if e.status == Status::Lost {
                        e.status = Status::Connecting;
                    }
                }
                Err(err) => {
                    host::log(LogLevel::Warn, &format!("monitor[{}] agent not started: {err}", e.config_id));
                    e.last_error = Some(format!("The monitor agent could not be started: {err}"));
                }
            }
        }
    }
    if e.status == Status::Connecting && e.last_error.is_none() && now_ms().saturating_sub(e.start_ms) > SLOW_CONNECT_MS {
        e.last_error = Some(format!(
            "No JMX connection on port {} yet. The application JVM may still be building or starting, or it did not get the JMX flags.",
            e.port
        ));
    }
    let ticked = out.iter().any(|m| m["cmd"] == "monitor.tick");
    out.push(status_message(e));
    (out, ticked)
}

fn status_message(e: &Entry) -> Value {
    json!({"cmd": "monitor.status", "configId": e.config_id, "status": e.status.as_str(), "port": e.port, "error": e.last_error})
}

/// Everything the view needs to show `config_id` from scratch (`pushState`, with the whole history).
pub fn snapshot(root: &str, config_id: &str) -> Vec<Value> {
    with_entries(|es| {
        let Some(e) = es.iter().find(|e| e.root == root && e.config_id == config_id) else { return Vec::new() };
        let id = &e.config_id;
        let mut out = vec![status_message(e)];
        for m in &e.history {
            out.push(json!({"cmd": "monitor.tick", "configId": id, "metrics": m, "startTime": e.start_ms}));
        }
        for (cmd, key, v) in [
            ("monitor.histogram", "histogram", &e.histogram),
            ("monitor.runtime", "runtime", &e.runtime),
            ("monitor.threads", "threads", &e.threads),
            ("monitor.actuator", "actuator", &e.actuator),
        ] {
            if let Some(v) = v {
                out.push(json!({"cmd": cmd, "configId": id, key: v}));
            }
        }
        for g in &e.gc {
            out.push(json!({"cmd": "monitor.gc", "configId": id, "gc": g}));
        }
        out
    })
}

/// The monitored runs of `root`: id and name.
pub fn monitored(root: &str) -> Vec<(String, String, String)> {
    with_entries(|es| es.iter().filter(|e| e.root == root).map(|e| (e.config_id.clone(), e.name.clone(), e.own_package.clone())).collect())
}

/// Writes `line` (a stdin command) to the agent of `config_id`.
pub fn send(root: &str, config_id: &str, line: &str) -> Result<(), String> {
    with_entries(|es| {
        let e = es.iter().find(|e| e.root == root && e.config_id == config_id).ok_or("This run is not monitored any more.")?;
        let a = e.agent.as_ref().ok_or("The monitor agent is not connected.")?;
        a.write(&format!("{line}\n")).map_err(|e| e.to_string())
    })
}

/// Resumes the poll timer after a plugin reload (the agents of the old instance are gone, but the
/// runs may still be up: they are monitored again).
pub fn on_activate() {
    for p in host::projects().unwrap_or_default() {
        let Ok(root) = p.root() else { continue };
        let st = RunState::load(&root);
        let file = match crate::store::ConfigStore::load(&p) {
            crate::store::Loaded::Ok(f) | crate::store::Loaded::Broken { last_good: Some(f), .. } => f,
            _ => continue,
        };
        for cfg in file.configs().0 {
            if let Some(port) = st.get(cfg.id()).filter(|r| r.is_up()).and_then(|r| r.monitor_port) {
                if !is_monitored(&root, cfg.id()) {
                    attach(&root, &cfg, port);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
