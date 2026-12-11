//! Persistent run records (storage `runs/<fnv(root)>`) and the heartbeat clock.

use openidea_plugin::host::storage;
use serde::{Deserialize, Serialize};

use crate::util::hash::fnv1a64_hex;

pub const HEARTBEAT_KEY: &str = "heartbeat-ms";
/// Records whose heartbeat is older than this belong to a previous IDE session.
pub const STALE_MS: u64 = 150_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunPhase {
    Queued,
    Preparing,
    Starting,
    Running,
    Rebuilding,
    Failed,
    Skipped,
    Stopping,
    /// The run belongs to an earlier plugin instance, or the host answered Stop with "unknown run".
    /// After a reload the host dropped its operations and only the Run tool window can stop it;
    /// after a crash restart it still has them, so Stop is still tried first.
    Detached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub config_id: String,
    pub ide_id: String,
    pub op_id: String,
    pub run_id: Option<String>,
    pub phase: RunPhase,
    pub started_ms: u64,
    pub watch_op_id: Option<String>,
    pub restart_pending: bool,
    /// Exit status of a `Failed` record (shown as "exited with <code>").
    #[serde(default)]
    pub exit_status: Option<i32>,
    /// Configuration type, selects the output patterns.
    #[serde(default)]
    pub kind: String,
    /// Last partial output line (at most `TAIL_MAX` bytes), so a pattern split across chunks matches.
    #[serde(default)]
    pub tail: String,
    /// Runs in a terminal session (`run-in-terminal`): `op_id` is the session's operation id, its
    /// key `rcm:<ide id>`. No readiness detection: `Running` from the start.
    #[serde(default)]
    pub terminal: bool,
    /// The plugin instance ([`instance_id`]) that started the run. The host drops every operation
    /// of a plugin it reloads, so a run of an earlier instance can no longer be controlled.
    #[serde(default)]
    pub instance_id: String,
    /// The phase before Stop, restored when no exit comes in time.
    #[serde(default)]
    pub before_stop: Option<RunPhase>,
    /// The Gradle configuration cache hint was shown for this run (`runs::config_cache`).
    #[serde(default)]
    pub config_cache_offered: bool,
    /// http-request: the status code of the last response seen in the run's output.
    #[serde(default)]
    pub http_status: Option<u16>,
    /// http-request: the output is inside a response's header block.
    #[serde(default)]
    pub http_in_headers: bool,
    /// http-request: the final response's headers were read; the output is not scanned any more.
    #[serde(default)]
    pub http_status_final: bool,
    /// Random per launch; the launch script writes it into the run's pid file
    /// (`launch-<fnv(root)>-<ide-id>_pid`), so a re-attach knows the file is this run's.
    #[serde(default)]
    pub launch_nonce: String,
    /// docker: the container the run attached to (after the auto-relink).
    #[serde(default)]
    pub container: String,
    /// Set when the run was re-attached after the host lost its operation (`runs::reattach`):
    /// the plugin then stops it by process id or through Docker itself.
    #[serde(default)]
    pub control: Option<Control>,
    /// Exit polls in a row that did not find the re-attached process (two end the run).
    #[serde(default)]
    pub poll_misses: u8,
    /// `Stopping`: when the stop counts as failed if no exit came (epoch ms).
    #[serde(default)]
    pub stop_deadline_ms: Option<u64>,
    /// Started with Debug (from the tree, or the IDE's Debug action per its run-started event):
    /// the row says "Debug", and Restart debugs again.
    #[serde(default)]
    pub debug: bool,
    /// Started with monitoring (`Run with Monitoring`): the JMX port the application JVM opens and
    /// the monitor agent reads. Restart monitors again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_port: Option<u16>,
    /// Started with the network monitor (`Run with Network Monitor`, Spring Boot): the loopback
    /// port the relay listens on and the application's network agent sends to. Restart keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_port: Option<u16>,
}

/// A process the plugin knows by pid and start time (the start time tells a reused pid apart).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub start: String,
}

/// How a re-attached run is controlled without the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "via", rename_all = "lowercase")]
pub enum Control {
    /// The launch script's process (and the watch run's, if it has one).
    Pid { main: Proc, #[serde(default)] watch: Option<Proc> },
    /// A Docker container.
    Docker { id: String },
}

/// Longest carried-over partial line.
pub const TAIL_MAX: usize = 4096;

impl RunRecord {
    pub fn new(config_id: &str, ide_id: &str, phase: RunPhase) -> Self {
        RunRecord {
            config_id: config_id.to_string(),
            ide_id: ide_id.to_string(),
            op_id: String::new(),
            run_id: None,
            phase,
            started_ms: now_ms(),
            watch_op_id: None,
            restart_pending: false,
            exit_status: None,
            kind: String::new(),
            tail: String::new(),
            terminal: false,
            instance_id: instance_id(),
            before_stop: None,
            config_cache_offered: false,
            http_status: None,
            http_in_headers: false,
            http_status_final: false,
            launch_nonce: String::new(),
            container: String::new(),
            control: None,
            poll_misses: 0,
            stop_deadline_ms: None,
            debug: false,
            monitor_port: None,
            net_port: None,
        }
    }

    /// The run's process may still be alive: every record except a `Failed` one whose run exited
    /// (a failure pattern matched on output keeps the process running, as in VS Code).
    pub fn is_live(&self) -> bool {
        self.phase != RunPhase::Failed || self.exit_status.is_none()
    }

    /// A placeholder of a dependency chain (`Queued`, or `Skipped` after an abort): no process exists.
    pub fn is_pending(&self) -> bool {
        matches!(self.phase, RunPhase::Queued | RunPhase::Skipped)
    }

    /// A process of this configuration is (or is about to be) alive.
    pub fn is_active(&self) -> bool {
        !self.is_pending() && self.is_live() && self.phase != RunPhase::Detached
    }

    /// The host may have lost the run (see [`RunPhase::Detached`]).
    pub fn is_detached(&self) -> bool {
        self.phase == RunPhase::Detached
    }

    /// Re-attached to a process by pid after a reload (shown as "Reattached").
    pub fn is_reattached(&self) -> bool {
        matches!(self.control, Some(Control::Pid { .. }))
    }

    /// A process of this configuration is up, whether or not the plugin still controls it.
    pub fn is_up(&self) -> bool {
        self.is_active() || self.is_detached()
    }

    /// The host may have given this record's op ids to other runs (a new run got one of them, or
    /// the host process was restarted): they no longer match any event. The op id keeps a
    /// [`LOST_OP`] mark, so Stop still goes the "host lost it" way instead of dropping the record.
    /// `true` when something changed.
    pub fn forget_op(&mut self) -> bool {
        let before = (self.op_id.clone(), self.watch_op_id.clone(), self.run_id.clone());
        if !self.op_id.is_empty() && !self.op_id.starts_with(LOST_OP) {
            self.op_id = format!("{LOST_OP}{}", self.op_id);
        }
        self.watch_op_id = None;
        self.run_id = None;
        before != (self.op_id.clone(), self.watch_op_id.clone(), self.run_id.clone())
    }
}

/// Prefix of an op id that no longer identifies the record's run (see [`RunRecord::forget_op`]).
pub const LOST_OP: &str = "lost:";
/// Storage key of the highest host op sequence number a launch of this plugin got.
const OP_SEQ_KEY: &str = "op-seq";

/// The sequence number of a host op id (`plugin-op-<n>`; the host counts them per process).
pub fn op_seq(op_id: &str) -> Option<u64> {
    let digits: String = op_id.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().ok()
}

/// Notes the op id of a fresh launch. `true` when it is not above every id an earlier launch got:
/// the host process was restarted (its op counter started over), so op ids that records of
/// earlier plugin instances hold may now name other runs.
pub fn note_op_seq(op_id: &str) -> bool {
    let Some(n) = op_seq(op_id) else { return false };
    let seen = storage::get(OP_SEQ_KEY).ok().flatten().and_then(|t| t.trim().parse::<u64>().ok());
    let _ = storage::set(OP_SEQ_KEY, &n.to_string());
    seen.is_some_and(|max| n <= max)
}

thread_local! {
    static INSTANCE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Random id of this plugin instance, made on first use (activation). Kept in memory only: a new
/// instance (reload, crash restart, idle reclaim) gets a new one.
pub fn instance_id() -> String {
    INSTANCE.with(|i| i.borrow_mut().get_or_insert_with(|| uuid::Uuid::new_v4().simple().to_string()).clone())
}

/// A fresh random launch nonce.
pub fn new_nonce() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Simulates a new plugin instance.
#[cfg(test)]
pub fn new_instance_for_test() {
    INSTANCE.with(|i| *i.borrow_mut() = None);
}

#[cfg(test)]
thread_local! {
    static TEST_CLOCK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn set_now_for_test(ms: u64) {
    TEST_CLOCK.with(|c| c.set(Some(ms)));
}

/// Wall clock in epoch milliseconds.
pub fn now_ms() -> u64 {
    #[cfg(test)]
    if let Some(t) = TEST_CLOCK.with(|c| c.get()) {
        return t;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub fn read_heartbeat() -> Option<u64> {
    storage::get(HEARTBEAT_KEY).ok().flatten()?.trim().parse().ok()
}

pub fn write_heartbeat() {
    let _ = storage::set(HEARTBEAT_KEY, &now_ms().to_string());
}

thread_local! {
    /// Roots whose run state was saved since the last [`take_saved`] (the event handler pushes
    /// the tree only for those).
    static SAVED: std::cell::RefCell<std::collections::BTreeSet<String>> = const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

/// The roots saved since the last call (and forgets them).
pub fn take_saved() -> std::collections::BTreeSet<String> {
    SAVED.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunState {
    root: String,
    pub records: Vec<RunRecord>,
}

impl RunState {
    fn key(root: &str) -> String {
        format!("runs/{}", fnv1a64_hex(root))
    }

    pub fn empty(root: &str) -> Self {
        RunState { root: root.to_string(), records: Vec::new() }
    }

    /// Unreadable or malformed storage counts as no runs.
    pub fn load(root: &str) -> Self {
        #[cfg(test)]
        crate::util::calls::hit("state_load");
        let records = storage::get(&Self::key(root))
            .ok()
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        RunState { root: root.to_string(), records }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn save(&self) {
        #[cfg(test)]
        crate::util::calls::hit("state_save");
        SAVED.with(|s| s.borrow_mut().insert(self.root.clone()));
        let key = Self::key(&self.root);
        if self.records.is_empty() {
            let _ = storage::delete(&key);
        } else if let Ok(text) = serde_json::to_string(&self.records) {
            let _ = storage::set(&key, &text);
        }
    }

    pub fn get(&self, config_id: &str) -> Option<&RunRecord> {
        self.records.iter().find(|r| r.config_id == config_id)
    }

    pub fn get_mut(&mut self, config_id: &str) -> Option<&mut RunRecord> {
        self.records.iter_mut().find(|r| r.config_id == config_id)
    }

    pub fn by_ide_id(&self, ide_id: &str) -> Option<&RunRecord> {
        self.records.iter().find(|r| r.ide_id == ide_id)
    }

    /// The record whose main run is `op_id`.
    pub fn by_op(&self, op_id: &str) -> Option<&RunRecord> {
        self.records.iter().find(|r| !op_id.is_empty() && r.op_id == op_id)
    }

    /// The record whose watch run is `op_id`.
    pub fn by_watch_op(&self, op_id: &str) -> Option<&RunRecord> {
        self.records.iter().find(|r| !op_id.is_empty() && r.watch_op_id.as_deref() == Some(op_id))
    }

    /// Replaces the record of the same config id, or appends.
    pub fn upsert(&mut self, rec: RunRecord) {
        match self.records.iter_mut().find(|r| r.config_id == rec.config_id) {
            Some(slot) => *slot = rec,
            None => self.records.push(rec),
        }
    }

    pub fn remove_by_op(&mut self, op_id: &str) -> Option<RunRecord> {
        let i = self.records.iter().position(|r| !op_id.is_empty() && r.op_id == op_id)?;
        Some(self.records.remove(i))
    }

    pub fn remove(&mut self, config_id: &str) -> Option<RunRecord> {
        let i = self.records.iter().position(|r| r.config_id == config_id)?;
        Some(self.records.remove(i))
    }

    /// Drops `Failed` records of runs that exited and `Skipped` placeholders (shown for one render
    /// only). A failure matched on the output of a run that is still alive stays until the run ends.
    pub fn drop_failed(&mut self) -> bool {
        let n = self.records.len();
        self.records.retain(|r| r.is_live() && r.phase != RunPhase::Skipped);
        self.records.len() != n
    }
}
