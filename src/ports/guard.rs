//! The port-conflict check before a start (`resolvePortConflict` of `ExecutionService.ts`).
//!
//! When a port the configuration binds is already listening (often an instance left over from an
//! earlier session, or another app), the user chooses: stop that process and start, start anyway,
//! or cancel. Re-attaching to the foreign process, as VS Code offers, is not possible here: the IDE
//! owns every run, and it cannot adopt a process it did not start.
//!
//! Anything that keeps the check from running (no shell permission, a failed scan, no known port)
//! lets the start go ahead: the tool then reports a real "address in use" itself.

use openidea_plugin::{host, PickItem, Project};

use super::{expected_ports, kill, scan, PortEntry};
use crate::model::RunConfig;
use crate::runs::state::RunState;

const KILL: &str = "kill";
const START: &str = "start";

/// How long a stopped process may take to exit before the start is given up (inside the 5 s
/// command budget, with the scans around it).
const KILL_WAIT_MS: u32 = 2000;

fn owner(e: &PortEntry) -> String {
    let name = if e.process_name.is_empty() { "another process" } else { &e.process_name };
    if e.pid > 0 {
        format!("{name} (PID {})", e.pid)
    } else {
        name.to_string()
    }
}

/// The question shown when `conflicts` (non-empty) hold the ports of `cfg`.
pub fn prompt(cfg: &RunConfig, conflicts: &[PortEntry]) -> (String, Vec<PickItem>) {
    let first = &conflicts[0];
    let title = format!("\"{}\": port {} is already in use by {}", cfg.name(), first.port, owner(first));
    let mut pids: Vec<u32> = conflicts.iter().map(|c| c.pid).filter(|p| *p > 0).collect();
    pids.dedup();
    let mut items = Vec::new();
    if !pids.is_empty() {
        let who: Vec<String> = conflicts.iter().filter(|c| c.pid > 0).map(owner).collect::<Vec<_>>();
        let mut who_unique: Vec<String> = Vec::new();
        for w in who {
            if !who_unique.contains(&w) {
                who_unique.push(w);
            }
        }
        items.push(
            PickItem::new(KILL, "Stop it and start")
                .description(&format!("Ends {} first, then starts \"{}\"", who_unique.join(", "), cfg.name())),
        );
    }
    items.push(PickItem::new(START, "Start anyway").description("The new run will likely fail with \"address already in use\""));
    (title, items)
}

/// Checks the ports of `cfg` before it starts. `Ok(true)`: go ahead; `Ok(false)`: the user
/// cancelled; `Err`: the old process could not be stopped (the start is not attempted).
pub fn check(project: &Project, cfg: &RunConfig) -> Result<bool, String> {
    // A configuration the plugin already runs is refused (or restarted) by the start itself.
    if let Ok(root) = project.root() {
        if RunState::load(&root).get(cfg.id()).is_some() {
            return Ok(true);
        }
    }
    let expected = expected_ports(project, cfg);
    if expected.is_empty() {
        return Ok(true);
    }
    let Ok(rows) = scan(project) else { return Ok(true) };
    let conflicts: Vec<PortEntry> = rows.into_iter().filter(|r| expected.contains(&r.port)).collect();
    if conflicts.is_empty() {
        return Ok(true);
    }
    let (title, items) = prompt(cfg, &conflicts);
    let choice = match host::pick(&title, &items) {
        Ok(c) => c,
        // No window to ask in (a start from an event): start as before.
        Err(_) => return Ok(true),
    };
    match choice.as_deref() {
        Some(START) => Ok(true),
        Some(KILL) => {
            let pids: Vec<u32> = conflicts.iter().map(|c| c.pid).filter(|p| *p > 0).collect();
            kill(project, &pids, KILL_WAIT_MS)?;
            let still = scan(project).unwrap_or_default().into_iter().find(|r| expected.contains(&r.port));
            match still {
                None => Ok(true),
                Some(r) => Err(format!(
                    "Port {} is still in use by {} after stopping the old process. \"{}\" was not started.",
                    r.port,
                    owner(&r),
                    cfg.name()
                )),
            }
        }
        _ => Ok(false),
    }
}
