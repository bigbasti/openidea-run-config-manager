//! Starting, stopping and tracking runs of configurations, with run state that survives idle reclaim.
//!
//! # Timer budget
//!
//! The host allows at most 16 pending `host::schedule` timers per plugin (more fail with
//! `Invalid`). Every timer the plugin uses has a fixed id, one for the whole plugin, whatever the
//! number of open projects, runs, stops or dependency chains:
//!
//! | id | purpose |
//! |----|---------|
//! | `heartbeat` | keeps the run state fresh while runs exist ([`controller`]) |
//! | `detect-slow` | the editor's slow detection ([`crate::editor::SLOW_TIMER`]) |
//! | `stop-timeout` | earliest stop deadline of all `Stopping` records ([`controller`]) |
//! | `orch` | earliest deadline (start timeout or delay) of all chains ([`orchestrator`]) |
//! | `reattach` | re-attach check of every open project ([`reattach`]) |
//! | `reattach-poll` | exit poll of every re-attached run ([`reattach`]) |
//!
//! Worst case: 6 pending timers. Scheduling an id again replaces it, so the count never grows
//! with load (`timer_ids_fit_the_host_budget`, and the 20-chain / 20-stop test in
//! `orchestrator`).

pub mod config_cache;
pub mod controller;
pub mod orchestrator;
pub mod ready;
pub mod reattach;
pub mod unlisted;
pub mod state;

pub use controller::{forget, on_activate, on_event, restart, run_in_terminal, start, start_as, start_with, stop, Watch};
pub use orchestrator::{run_group, run_group_as, start_with_deps, start_with_deps_as, start_with_deps_monitored, start_with_deps_network, stop_group};
pub use state::{RunPhase, RunRecord, RunState};

#[cfg(test)]
mod tests {
    /// Every timer id the plugin schedules; the host's limit is 16 pending timers per plugin.
    pub const TIMER_IDS: [&str; 8] = [
        "heartbeat",
        crate::editor::SLOW_TIMER,
        super::controller::STOP_TIMER,
        super::orchestrator::CHAIN_TIMER,
        super::reattach::CHECK_TIMER,
        super::reattach::POLL_TIMER,
        crate::monitor::POLL_TIMER,
        crate::netmon::POLL_TIMER,
    ];

    #[test]
    fn timer_ids_fit_the_host_budget() {
        let unique: std::collections::BTreeSet<_> = TIMER_IDS.iter().collect();
        assert_eq!(unique.len(), TIMER_IDS.len());
        assert!(TIMER_IDS.len() <= 16);
        // Each `host::schedule` call site schedules one of these fixed ids (none builds an id from
        // a root, config or step): heartbeat, stop-timeout, orch, detect-slow, and the re-attach
        // helper (`reattach` / `reattach-poll`), and the monitor poll (`monitor-poll`).
        let calls: Vec<String> = sources("src").into_iter().filter(|(p, _)| !p.ends_with("runs/mod.rs")).flat_map(|(p, text)| {
            text.lines().filter(|l| l.contains("host::schedule(")).map(|l| format!("{p}: {}", l.trim())).collect::<Vec<_>>()
        }).collect();
        let fixed = ["host::schedule(HEARTBEAT_TIMER,", "host::schedule(STOP_TIMER,", "host::schedule(CHAIN_TIMER,", "host::schedule(SLOW_TIMER,", "host::schedule(id, after_ms)", "host::schedule(POLL_TIMER, POLL_MS)", "host::schedule(POLL_TIMER, POLL_MS)"];
        assert_eq!(calls.len(), fixed.len(), "{calls:#?}");
        assert!(calls.iter().all(|c| fixed.iter().any(|f| c.contains(f))), "{calls:#?}");
    }

    fn sources(dir: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.extend(sources(p.to_str().unwrap()));
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push((p.display().to_string(), std::fs::read_to_string(&p).unwrap_or_default()));
            }
        }
        out
    }
}

#[cfg(test)]
mod debug_tests;
