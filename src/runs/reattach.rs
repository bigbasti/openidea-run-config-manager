//! Re-attaching runs after the host lost them (port of `reattachOnStartup.ts`, by pid instead of port).
//!
//! A plugin reload drops every operation of the plugin on the host, so a live run becomes
//! `Detached`: no exit event will come and the host cannot stop it. Every launch script writes the
//! run's pid file (`launch::PidFile`: pid, process start time, launch nonce) right before the
//! program runs. On activation and when the tree page is ready, a timer `reattach:<fnv(root)>`
//! checks each detached record of the project:
//! - docker: `docker inspect -f {{.State.Running}} <id>`: running ⇒ `Running`, controlled through
//!   Docker; otherwise the record goes.
//! - others: the pid file must carry the record's nonce and the pid must be alive with the stored
//!   start time (a reused pid has another one) ⇒ `Running`, controlled by pid ("Reattached");
//!   otherwise the record goes. A record without a nonce or pid file (started before this
//!   version) stays detached.
//!
//! While a project has controlled records, the timer `reattach-poll:<fnv(root)>` checks them
//! every 5 s and removes the ended ones (exit status unknown: a normal end). Stop terminates the
//! process group (then KILL after 5 s), or runs `docker stop`. Everything that runs a process
//! runs inside `host::begin_task`; the listing and the tree never probe.

use std::collections::HashMap;

use openidea_plugin::{host, LogLevel, Project};

use super::state::{self, Control, Proc, RunPhase, RunRecord, RunState};
use crate::launch::scripts::pid_path;
use crate::probe;
use crate::proc::run_script_watched;
use crate::store::{ConfigStore, Loaded};
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;

pub const CHECK_PREFIX: &str = "reattach:";
pub const POLL_PREFIX: &str = "reattach-poll:";
const CHECK_AFTER_MS: u32 = 500;
pub const POLL_EVERY_MS: u32 = 10_000;
/// Cap of one liveness check (one batched script for the whole project).
const CHECK_CAP_MS: u64 = 10_000;
/// TERM, up to 5 s of waiting, KILL.
const KILL_CAP_MS: u64 = 20_000;
/// `docker stop` waits up to 10 s for the container before it kills it.
const DOCKER_STOP_CAP_MS: u64 = 30_000;

fn log(level: LogLevel, msg: &str) {
    host::log(level, msg);
}

pub fn check_timer(root: &str) -> String {
    format!("{CHECK_PREFIX}{}", fnv1a64_hex(root))
}

pub fn poll_timer(root: &str) -> String {
    format!("{POLL_PREFIX}{}", fnv1a64_hex(root))
}

fn schedule(id: &str, after_ms: u32) {
    if let Err(e) = host::schedule(id, after_ms) {
        log(LogLevel::Warn, &format!("timer {id}: {e}"));
    }
}

/// Schedules the re-attach check of `root` when it has a detached record (one timer per project;
/// scheduling again replaces it). Never probes.
pub fn schedule_check(root: &str) {
    if RunState::load(root).records.iter().any(|r| r.is_detached() && r.control.is_none()) {
        schedule(&check_timer(root), CHECK_AFTER_MS);
    }
}

/// Keeps the exit poll of `root` running while it has a re-attached record.
pub fn schedule_poll(root: &str) {
    if RunState::load(root).records.iter().any(|r| r.control.is_some()) {
        schedule(&poll_timer(root), POLL_EVERY_MS);
    }
}

/// A re-attach timer fired.
pub fn on_timer(id: &str) {
    let (hash, poll) = match (id.strip_prefix(POLL_PREFIX), id.strip_prefix(CHECK_PREFIX)) {
        (Some(h), _) => (h, true),
        (None, Some(h)) => (h, false),
        _ => return,
    };
    let Ok(projects) = host::projects() else { return };
    let Some((project, root)) = projects.into_iter().find_map(|p| {
        let r = p.root().ok()?;
        (fnv1a64_hex(&r) == hash).then_some((p, r))
    }) else {
        return;
    };
    if poll {
        poll_now(&project, &root);
    } else {
        check_now(&project, &root);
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
    let mut parts = vec![Word::lit("docker").render_arg(p)];
    parts.extend(args.iter().map(|a| Word::lit(a).render_arg(p)));
    let line = parts.join(" ");
    if p.is_windows() { format!("& {line}") } else { line }
}

/// One line `k<i>=<answer>` per probe.
pub fn probe_script(probes: &[Probe], p: Platform) -> String {
    let mut out = Vec::new();
    for (i, pr) in probes.iter().enumerate() {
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

/// The exit poll's probe: one plain sub-second shell call (no progress task, so the status bar
/// does not flash every 10 s), bounded by the host's call deadline.
fn ask_quiet(project: &Project, probes: &[Probe]) -> Option<HashMap<usize, String>> {
    match probe::run_script(project, &probe_script(probes, platform::current())) {
        Ok(out) => Some(parse_answers(&out.stdout)),
        Err(e) => {
            log(LogLevel::Warn, &format!("checking re-attached runs: {e}"));
            None
        }
    }
}

fn alive(answers: &HashMap<usize, String>, i: usize, proc: &Proc) -> bool {
    answers.get(&i).is_some_and(|s| !s.is_empty() && *s == normalize(&proc.start))
}

fn running(answers: &HashMap<usize, String>, i: usize) -> bool {
    answers.get(&i).is_some_and(|s| s == "true")
}

/// The container of a docker record: the one it attached to, else the configuration's.
fn container_of(project: &Project, r: &RunRecord) -> String {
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
    let Some(answers) = ask_quiet(project, &probes) else {
        schedule_poll(root);
        return;
    };
    // A run ends after two misses in a row: one failed `ps`/`docker` call must not drop it.
    let mut ended = Vec::new();
    let mut st = RunState::load(root);
    let before = st.clone();
    for (id, c, at) in watched {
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
                restart.push((id.clone(), r.terminal));
            }
            if let Control::Pid { watch: Some(w), .. } = c {
                leftovers.push(w);
            }
            host::cancel_schedule(&super::controller::stop_timer(root, &id));
            st.remove(&id);
        }
        st.save();
        if !leftovers.is_empty() {
            // The main process ended: its watcher goes with it, as `run_exited` stops the watch run.
            let _ = kill(project, &leftovers, "Stopping a watcher");
        }
        for (id, terminal) in restart {
            let r = if terminal { super::controller::run_in_terminal(project, &id) } else { super::controller::start(project, &id) };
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
