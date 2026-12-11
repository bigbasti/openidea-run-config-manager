//! Re-attaching runs after the host lost them (port of `reattachOnStartup.ts`, by pid instead of port).
//!
//! A plugin reload drops every operation of the plugin on the host, so a live run becomes
//! `Detached`: no exit event will come and the host cannot stop it. Every launch script writes the
//! run's pid file (`launch::PidFile`: pid, process start time, launch nonce) right before the
//! program runs. On activation and when the tree page is ready, the timer `reattach` checks each
//! detached record of every open project:
//! - docker: `docker inspect -f {{.State.Running}} <id>`: running ⇒ `Running`, controlled through
//!   Docker; otherwise the record goes.
//! - others: the pid file must carry the record's nonce and the pid must be alive with the stored
//!   start time (a reused pid has another one) ⇒ `Running`, controlled by pid ("Reattached");
//!   otherwise the record goes. A record without a nonce or pid file (started before this
//!   version) stays detached.
//!
//! While a project has controlled records, the timer `reattach-poll` checks them every 10 s
//! ([`POLL_EVERY_MS`]) and removes the ended ones (exit status unknown: a normal end). Both timers
//! are one per plugin (they sweep every open project), so they count twice against the host's
//! limit of 16 pending timers however many projects are open. Stop terminates the
//! process group (then KILL after 5 s), or runs `docker stop`. Everything that runs a process
//! runs inside `host::begin_task`, except the exit poll (ruling R23: no status-bar flash every
//! 10 s): its pid probes are one sub-second plain call, and each Docker probe is a child process
//! capped at a few seconds. The listing and the tree never probe.

use std::collections::HashMap;

use openidea_plugin::{host, LogLevel, Project};

use super::state::{self, Control, Proc, RunPhase, RunRecord, RunState};
use crate::launch::scripts::pid_path;
use crate::probe;
use crate::proc::{run_script_capped, run_script_watched};
use crate::store::{ConfigStore, Loaded};
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;

/// The re-attach check of every open project.
pub const CHECK_TIMER: &str = "reattach";
/// The exit poll of every open project.
pub const POLL_TIMER: &str = "reattach-poll";
const CHECK_AFTER_MS: u32 = 500;
pub const POLL_EVERY_MS: u32 = 10_000;
/// Cap of one liveness check (one batched script for the whole project).
const CHECK_CAP_MS: u64 = 10_000;
/// TERM, up to 5 s of waiting, KILL.
const KILL_CAP_MS: u64 = 20_000;
/// One Docker probe of the quiet exit poll.
const DOCKER_POLL_CAP_MS: u64 = 5_000;
/// `docker stop` waits up to 10 s for the container before it kills it.
const DOCKER_STOP_CAP_MS: u64 = 30_000;

fn log(level: LogLevel, msg: &str) {
    host::log(level, msg);
}

/// Schedules [`CHECK_TIMER`] or [`POLL_TIMER`] (the only ids this module uses).
fn schedule(id: &'static str, after_ms: u32) {
    if let Err(e) = host::schedule(id, after_ms) {
        log(LogLevel::Warn, &format!("timer {id}: {e}"));
    }
}

/// Schedules the re-attach check when `root` has a detached record (one timer for every project;
/// scheduling again replaces it). Never probes.
pub fn schedule_check(root: &str) {
    if RunState::load(root).records.iter().any(|r| r.is_detached() && r.control.is_none()) {
        schedule(CHECK_TIMER, CHECK_AFTER_MS);
    }
}

/// Keeps the exit poll running while `root` has a re-attached record.
pub fn schedule_poll(root: &str) {
    if RunState::load(root).records.iter().any(|r| r.control.is_some()) {
        schedule(POLL_TIMER, POLL_EVERY_MS);
    }
}

/// A re-attach timer fired: the check or the poll of every open project.
pub fn on_timer(id: &str) {
    let poll = id == POLL_TIMER;
    for project in host::projects().unwrap_or_default() {
        let Ok(root) = project.root() else { continue };
        if poll {
            poll_now(&project, &root);
        } else {
            check_now(&project, &root);
        }
    }
}

// ---- pid files ----

/// The content of a pid file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PidInfo {
    pub pid: u32,
    pub start: String,
    pub nonce: String,
}

/// Whitespace-insensitive start time (`ps -o lstart=` pads the day of month).
pub fn normalize(start: &str) -> String {
    start.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_pid_file(text: &str) -> Option<PidInfo> {
    let field = |k: &str| text.lines().map(|l| l.trim_end_matches('\r')).find_map(|l| l.strip_prefix(k)).map(str::trim);
    Some(PidInfo { pid: field("pid=")?.parse().ok().filter(|p| *p > 0)?, start: normalize(field("start=")?), nonce: field("nonce=")?.to_string() })
}

fn read_pid(root: &str, file_id: &str) -> Option<PidInfo> {
    let path = pid_path(root, file_id).ok()?;
    parse_pid_file(&host::fs::read_file(&path).ok()?)
}

// ---- liveness probes ----

/// One question of a batched liveness script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// The start time of a pid (empty when it is gone).
    Start(u32),
    /// `true` when the container is running.
    Docker(String),
}

/// `docker args…` as one quoted command line of `p` (PowerShell: with the call operator).
fn docker_line(args: &[&str], p: Platform) -> String {
    probe::line_on(p, "docker", args)
}

/// One line `k<i>=<answer>` per probe.
pub fn probe_script(probes: &[Probe], p: Platform) -> String {
    let indexed: Vec<(usize, Probe)> = probes.iter().cloned().enumerate().collect();
    probe_script_at(&indexed, p)
}

/// [`probe_script`] for probes that keep their index in a larger batch.
fn probe_script_at(probes: &[(usize, Probe)], p: Platform) -> String {
    let mut out = Vec::new();
    for (i, pr) in probes {
        let i = *i;
        out.push(match (pr, p.is_windows()) {
            (Probe::Start(pid), false) => format!("echo \"k{i}=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p {pid} 2>/dev/null)\""),
            (Probe::Start(pid), true) => format!(
                "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($p) {{ 'k{i}=' + $p.StartTime.ToUniversalTime().ToString('o') }} else {{ 'k{i}=' }}"
            ),
            (Probe::Docker(id), false) => format!("echo \"k{i}=$({} 2>/dev/null)\"", docker_line(&["inspect", "-f", "{{.State.Running}}", id], p)),
            (Probe::Docker(id), true) => {
                format!("'k{i}=' + (({} 2>$null) -join '')", docker_line(&["inspect", "-f", "{{.State.Running}}", id], p))
            }
        });
    }
    out.join("\n")
}

fn parse_answers(stdout: &str) -> HashMap<usize, String> {
    stdout
        .lines()
        .filter_map(|l| {
            let (k, v) = l.trim_end_matches('\r').split_once('=')?;
            Some((k.strip_prefix('k')?.parse().ok()?, normalize(v)))
        })
        .collect()
}

/// Runs the probes as one script under a task; `None` when the script could not run.
fn ask(project: &Project, probes: &[Probe], title: &str) -> Option<HashMap<usize, String>> {
    if probes.is_empty() {
        return Some(HashMap::new());
    }
    let task = host::begin_task(title, false);
    match run_script_watched(project, &probe_script(probes, platform::current()), &task, CHECK_CAP_MS) {
        Ok(out) => Some(parse_answers(&out.stdout)),
        Err(e) => {
            log(LogLevel::Warn, &format!("{title}: {e:?}"));
            None
        }
    }
}

/// The exit poll's probes, without a progress task (the status bar must not flash every 10 s):
/// the pid probes as one plain sub-second shell call; each Docker probe as its own child process
/// killed after [`DOCKER_POLL_CAP_MS`], so a hung Docker daemon can never run the call into the
/// host's deadline. A probe that got no answer in time is left out of the answers and listed in
/// the second set (unknown, not a miss). `None` when the pid probes could not run.
fn ask_quiet(project: &Project, probes: &[Probe]) -> Option<(HashMap<usize, String>, std::collections::HashSet<usize>)> {
    let p = platform::current();
    let mut answers = HashMap::new();
    let mut unknown = std::collections::HashSet::new();
    let pids: Vec<(usize, Probe)> = probes.iter().cloned().enumerate().filter(|(_, pr)| matches!(pr, Probe::Start(_))).collect();
    if !pids.is_empty() {
        let script = probe_script_at(&pids, p);
        match probe::run_script(project, &script) {
            Ok(out) => answers.extend(parse_answers(&out.stdout)),
            Err(e) => {
                log(LogLevel::Warn, &format!("checking re-attached runs: {e}"));
                return None;
            }
        }
    }
    for (i, pr) in probes.iter().enumerate().filter(|(_, pr)| matches!(pr, Probe::Docker(_))) {
        match run_script_capped(project, &probe_script_at(&[(i, pr.clone())], p), DOCKER_POLL_CAP_MS) {
            Ok(out) => answers.extend(parse_answers(&out.stdout)),
            Err(e) => {
                log(LogLevel::Warn, &format!("checking a re-attached container: {e:?}"));
                unknown.insert(i);
            }
        }
    }
    Some((answers, unknown))
}

fn alive(answers: &HashMap<usize, String>, i: usize, proc: &Proc) -> bool {
    answers.get(&i).is_some_and(|s| !s.is_empty() && *s == normalize(&proc.start))
}

fn running(answers: &HashMap<usize, String>, i: usize) -> bool {
    answers.get(&i).is_some_and(|s| s == "true")
}

/// The container of a docker record: the one it attached to, else the configuration's.
pub(crate) fn container_of(project: &Project, r: &RunRecord) -> String {
    if !r.container.trim().is_empty() {
        return r.container.trim().to_string();
    }
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => {
            f.find(&r.config_id).map(|c| c.opt_str("containerId").trim().to_string()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

enum Plan {
    Docker { id: String, at: usize },
    Pid { main: Proc, at: usize, watch: Option<(Proc, usize)> },
    Remove(&'static str),
}

fn proc_of(info: PidInfo) -> Proc {
    Proc { pid: info.pid, start: info.start }
}

/// The re-attach check of one project.
pub fn check_now(project: &Project, root: &str) {
    let st = RunState::load(root);
    let mut probes = Vec::new();
    let mut plans: Vec<(String, Plan)> = Vec::new();
    for r in st.records.iter().filter(|r| r.is_detached() && r.control.is_none()) {
        if r.kind == "docker" {
            let id = container_of(project, r);
            if !id.is_empty() {
                probes.push(Probe::Docker(id.clone()));
                plans.push((r.config_id.clone(), Plan::Docker { id, at: probes.len() - 1 }));
            }
            continue;
        }
        if r.launch_nonce.is_empty() {
            // Started before pid files existed: cannot be verified, stays detached.
            continue;
        }
        let Some(info) = read_pid(root, &r.ide_id) else { continue };
        if info.nonce != r.launch_nonce {
            plans.push((r.config_id.clone(), Plan::Remove("its pid file belongs to a later launch")));
            continue;
        }
        if info.start.is_empty() {
            // `ps` gave no start time at launch: the pid alone could be reused, so it is not trusted.
            continue;
        }
        probes.push(Probe::Start(info.pid));
        let at = probes.len() - 1;
        let watch = r
            .watch_op_id
            .as_ref()
            .and_then(|_| read_pid(root, &format!("{}.watch", r.ide_id)))
            .filter(|w| w.nonce == r.launch_nonce && !w.start.is_empty())
            .map(|w| {
                probes.push(Probe::Start(w.pid));
                (proc_of(w), probes.len() - 1)
            });
        plans.push((r.config_id.clone(), Plan::Pid { main: proc_of(info), at, watch }));
    }
    if plans.is_empty() {
        return;
    }
    let Some(answers) = ask(project, &probes, "Re-attaching runs") else { return };
    // The state may have changed while the script ran: only records still waiting are touched.
    let mut st = RunState::load(root);
    let me = state::instance_id();
    for (id, plan) in plans {
        let Some(r) = st.get_mut(&id).filter(|r| r.is_detached() && r.control.is_none()) else { continue };
        let control = match plan {
            Plan::Docker { id, at } if running(&answers, at) => Some(Control::Docker { id }),
            Plan::Pid { main, at, watch } if alive(&answers, at, &main) => {
                let watch = watch.filter(|(w, i)| alive(&answers, *i, w)).map(|(w, _)| w);
                Some(Control::Pid { main, watch })
            }
            Plan::Remove(why) => {
                log(LogLevel::Info, &format!("re-attach of {id}: {why}; dropped"));
                None
            }
            _ => {
                log(LogLevel::Info, &format!("re-attach of {id}: the process is gone; dropped"));
                None
            }
        };
        match control {
            Some(c) => {
                log(LogLevel::Info, &format!("re-attached {id} ({c:?})"));
                r.phase = RunPhase::Running;
                r.control = Some(c);
                r.poll_misses = 0;
                r.instance_id = me.clone();
                r.before_stop = None;
            }
            None => {
                st.remove(&id);
            }
        }
    }
    st.save();
    schedule_poll(root);
    super::orchestrator::poll_all();
}

/// The exit poll of one project: re-attached runs whose process is gone are removed (a restart
/// waiting for them starts now).
pub fn poll_now(project: &Project, root: &str) {
    let st = RunState::load(root);
    let mut probes = Vec::new();
    let mut watched: Vec<(String, Control, usize)> = Vec::new();
    for r in &st.records {
        let Some(c) = &r.control else { continue };
        probes.push(match c {
            Control::Pid { main, .. } => Probe::Start(main.pid),
            Control::Docker { id } => Probe::Docker(id.clone()),
        });
        watched.push((r.config_id.clone(), c.clone(), probes.len() - 1));
    }
    if watched.is_empty() {
        return;
    }
    let Some((answers, unknown)) = ask_quiet(project, &probes) else {
        schedule_poll(root);
        return;
    };
    // A run ends after two misses in a row: one failed `ps`/`docker` call must not drop it.
    let mut ended = Vec::new();
    let mut st = RunState::load(root);
    let before = st.clone();
    for (id, c, at) in watched {
        if unknown.contains(&at) {
            continue;
        }
        let up = match &c {
            Control::Pid { main, .. } => alive(&answers, at, main),
            Control::Docker { .. } => running(&answers, at),
        };
        let Some(r) = st.get_mut(&id).filter(|r| r.control.as_ref() == Some(&c)) else { continue };
        if up {
            r.poll_misses = 0;
        } else if r.poll_misses == 0 {
            r.poll_misses = 1;
        } else {
            ended.push((id, c));
        }
    }
    if st != before {
        st.save();
    }
    if !ended.is_empty() {
        let mut st = RunState::load(root);
        let mut leftovers = Vec::new();
        let mut restart = Vec::new();
        for (id, c) in ended {
            // Only a record still controlled the same way (no new start, no host heal meanwhile).
            let Some(r) = st.get(&id).filter(|r| r.control.as_ref() == Some(&c)) else { continue };
            log(LogLevel::Info, &format!("re-attached run of {id} ended"));
            if r.restart_pending {
                restart.push((id.clone(), r.terminal, r.debug, super::controller::Watch::of(r)));
            }
            if let Control::Pid { watch: Some(w), .. } = c {
                leftovers.push(w);
            }
            st.remove(&id);
        }
        st.save();
        super::controller::arm_stop_timer();
        if !leftovers.is_empty() {
            // The main process ended: its watcher goes with it, as `run_exited` stops the watch run.
            let _ = kill(project, &leftovers, "Stopping a watcher");
        }
        for (id, terminal, debug, watch) in restart {
            let r = if terminal { super::controller::run_in_terminal(project, &id) } else { super::controller::start_with(project, &id, debug, watch) };
            if let Err(e) = r {
                log(LogLevel::Warn, &format!("restart of {id} failed: {e}"));
            }
        }
        super::orchestrator::poll_all();
    }
    schedule_poll(root);
}

// ---- stopping ----

/// The script that ends `procs` (each only while its start time still matches): the process
/// group, else the process, with TERM; after 5 s KILL the same way (Windows: `taskkill /T`, then
/// `/F`). Prints `gone` or `alive` for the first one.
pub fn kill_script(procs: &[Proc], p: Platform) -> String {
    let mut out = Vec::new();
    if p.is_windows() {
        for (i, pr) in procs.iter().enumerate() {
            out.push(format!(
                "$t{i} = $false; $p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($p -and $p.StartTime.ToUniversalTime().ToString('o') -eq {start}) {{ $t{i} = $true; taskkill /PID {pid} /T 2>&1 | Out-Null }}",
                pid = pr.pid,
                start = Word::lit(&normalize(&pr.start)).render(p)
            ));
        }
        let alive: Vec<String> =
            procs.iter().enumerate().map(|(i, pr)| format!("($t{i} -and (Get-Process -Id {} -ErrorAction SilentlyContinue))", pr.pid)).collect();
        out.push(format!("function Alive {{ [bool]({}) }}", alive.join(" -or ")));
        out.push("for ($i = 0; $i -lt 50 -and (Alive); $i++) { Start-Sleep -Milliseconds 100 }".into());
        let force: Vec<String> = procs.iter().enumerate().map(|(i, pr)| format!(
                "if ($t{i}) {{ $p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($p -and $p.StartTime.ToUniversalTime().ToString('o') -eq {start}) {{ taskkill /PID {pid} /T /F 2>&1 | Out-Null }} }}",
                pid = pr.pid,
                start = Word::lit(&normalize(&pr.start)).render(p)
            )).collect();
        out.push(format!("if (Alive) {{ {}; Start-Sleep -Milliseconds 500 }}", force.join("; ")));
        out.push(format!("if ($t0 -and (Get-Process -Id {} -ErrorAction SilentlyContinue)) {{ 'alive' }} else {{ 'gone' }}", procs[0].pid));
    } else {
        // `kill -s SIG -- -<pgid>`: dash rejects `kill -TERM -- -<pgid>` ("Illegal number").
        let same_start = |pr: &Proc| {
            format!(
                "s=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p {pid} 2>/dev/null); set -- $s; [ \"$*\" = {start} ]",
                pid = pr.pid,
                start = Word::lit(&normalize(&pr.start)).render(p)
            )
        };
        for (i, pr) in procs.iter().enumerate() {
            out.push(format!(
                "t{i}=0; if {check}; then t{i}=1; kill -s TERM -- -{pid} 2>/dev/null || kill -s TERM {pid} 2>/dev/null; fi",
                check = same_start(pr),
                pid = pr.pid
            ));
        }
        // Alive while the process or its group (children of a leader that already exited) is.
        let alive: Vec<String> = procs
            .iter()
            .enumerate()
            .map(|(i, pr)| format!("{{ [ \"$t{i}\" = 1 ] && {{ kill -s 0 -- -{pid} 2>/dev/null || kill -s 0 {pid} 2>/dev/null; }}; }}", pid = pr.pid))
            .collect();
        out.push(format!("alive() {{ {}; }}", alive.join(" || ")));
        out.push("i=0; while [ $i -lt 50 ] && alive; do sleep 0.1; i=$((i+1)); done".into());
        // KILL only what is still ours: the process with its start time, or its surviving group.
        let force: Vec<String> = procs
            .iter()
            .enumerate()
            .map(|(i, pr)| {
                format!(
                    "if [ \"$t{i}\" = 1 ]; then if {check}; then kill -s KILL -- -{pid} 2>/dev/null || kill -s KILL {pid} 2>/dev/null; elif kill -s 0 -- -{pid} 2>/dev/null; then kill -s KILL -- -{pid} 2>/dev/null; fi; fi",
                    check = same_start(pr),
                    pid = pr.pid
                )
            })
            .collect();
        out.push(format!("if alive; then {}; sleep 0.5; fi", force.join("; ")));
        out.push(format!(
            "if [ \"$t0\" = 1 ] && {{ kill -s 0 -- -{pid} 2>/dev/null || kill -s 0 {pid} 2>/dev/null; }}; then echo alive; else echo gone; fi",
            pid = procs[0].pid
        ));
    }
    out.join("\n")
}

/// Ends `procs` under a task; `Ok(true)` when the first one is gone.
fn kill(project: &Project, procs: &[Proc], title: &str) -> Result<bool, String> {
    if procs.is_empty() {
        return Ok(true);
    }
    let task = host::begin_task(title, false);
    match run_script_watched(project, &kill_script(procs, platform::current()), &task, KILL_CAP_MS) {
        Ok(out) => Ok(!out.stdout.lines().any(|l| l.trim() == "alive")),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Stops a re-attached run without the host: `Ok(true)` when it is gone.
pub fn stop_controlled(project: &Project, name: &str, control: &Control) -> Result<bool, String> {
    match control {
        Control::Pid { main, watch } => {
            let mut procs = vec![main.clone()];
            procs.extend(watch.clone());
            kill(project, &procs, &format!("Stopping {name}"))
        }
        Control::Docker { id } => {
            let task = host::begin_task(&format!("Stopping {name}"), false);
            match run_script_watched(project, &docker_line(&["stop", id], platform::current()), &task, DOCKER_STOP_CAP_MS) {
                Ok(out) if out.status == Some(0) => Ok(true),
                Ok(out) => Err(format!("docker stop {id} failed: {}", probe::combined(&out).trim())),
                Err(e) => Err(format!("docker stop {id}: {e:?}")),
            }
        }
    }
}

#[cfg(test)]
#[path = "reattach_tests.rs"]
mod tests;
