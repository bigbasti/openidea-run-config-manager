//! Starts and stops runs through the host and reacts to run events.

use openidea_plugin::host::Command;
use openidea_plugin::{Error, Event, EventKind, LogLevel, Project, RunOutputEvent, RunStartOptions, host};

use super::config_cache;
use super::ready;
use super::reattach;
use super::unlisted;
use super::state::{self, RunPhase, RunRecord, RunState, TAIL_MAX, now_ms};
use crate::caps;
use crate::launch::scripts::write_script;
use crate::adapters;
use crate::launch::{DebugKind, LaunchCtx, Variant, DEBUG_ARG, env_files, ids};
use crate::model::RunConfig;
use crate::store::{ConfigStore, Loaded};
use crate::util::platform;

const HEARTBEAT_TIMER: &str = "heartbeat";
const HEARTBEAT_EVERY_MS: u32 = 60_000;
/// The one stop-timeout timer of the plugin: it fires at the earliest `stop_deadline_ms` of the
/// `Stopping` records of every open project.
pub(crate) const STOP_TIMER: &str = "stop-timeout";
/// A stopped run that has not exited after this long is shown as running again.
const STOP_TIMEOUT_MS: u32 = 15_000;
const TITLE: &str = "Run Configurations";
const RUN_WINDOW_HINT: &str = "Use the Stop button in the Run tool window.";
/// Why a detached configuration is not started again.
pub const DETACHED_RUN_HINT: &str = "it is still tracked as running (detached) \u{2014} Stop it first or Forget it";
/// Records without an op id older than this are leftovers of an interrupted start.
pub const LEFTOVER_MS: u64 = 30_000;

fn log(level: LogLevel, msg: &str) {
    host::log(level, msg);
}

fn arm_heartbeat() {
    state::write_heartbeat();
    if let Err(e) = host::schedule(HEARTBEAT_TIMER, HEARTBEAT_EVERY_MS) {
        log(LogLevel::Warn, &format!("heartbeat timer: {e}"));
    }
}

/// Starts a run of `config_id`; returns the host's operation id.
pub fn start(project: &Project, config_id: &str) -> Result<String, String> {
    start_as(project, config_id, false)
}

/// Starts a run of `config_id`, with Debug when `debug` (see [`DebugKind`]); returns the host's
/// operation id.
pub fn start_as(project: &Project, config_id: &str, debug: bool) -> Result<String, String> {
    start_with(project, config_id, debug, Watch::Off)
}

/// What watches a run besides the debugger (at most one, as in VS Code).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Watch {
    #[default]
    Off,
    /// `Run with Monitoring`: JMX on a free port, read by the monitor agent for the Monitor view.
    Jmx,
    /// `Run with Network Monitor`: the network agent in the application JVM sends its HTTP
    /// exchanges to a loopback relay, for the Network view.
    Network,
}

impl Watch {
    /// How the run of `r` was started (Restart starts it the same way).
    pub fn of(r: &RunRecord) -> Watch {
        if r.monitor_port.is_some() {
            Watch::Jmx
        } else if r.net_port.is_some() {
            Watch::Network
        } else {
            Watch::Off
        }
    }
}

/// Starts a run of `config_id`, with Debug when `debug` and watched as `watch` (`Run / Debug with
/// Monitoring`, `Run / Debug with Network Monitor`); returns the host's operation id.
pub fn start_with(project: &Project, config_id: &str, debug: bool, watch: Watch) -> Result<String, String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let mut st = RunState::load(&root);
    refuse_busy(&st, config_id)?;
    let file = match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f,
        Loaded::Missing => return Err("no run.json".into()),
        Loaded::Broken { error, .. } => return Err(error),
    };
    let (configs, _) = file.configs();
    let ide_id = ids::ide_ids(&configs)
        .into_iter()
        .find(|(c, _)| c == config_id)
        .map(|(_, i)| i)
        .ok_or_else(|| format!("unknown configuration {config_id}"))?;
    let cfg = configs.iter().find(|c| c.id() == config_id).ok_or_else(|| format!("unknown configuration {config_id}"))?;
    let Some(adapter) = adapters::adapter(cfg.kind()) else {
        return Err(adapters::unsupported_message(cfg.kind()));
    };

    // A configuration that still needs something (auto-created ones may) says so instead of failing in the tool.
    if let Some(e) = adapter.validate(cfg).first() {
        return Err(format!("{} is incomplete: {}. Open it with Edit to complete it.", cfg.name(), e.message));
    }

    let debugger = adapter.debugger(cfg);
    if debug && debugger.is_none() {
        return Err(format!("Debug is not supported for {} configurations.", crate::model::type_label(cfg.kind())));
    }

    let mut rec = RunRecord::new(config_id, &ide_id, RunPhase::Preparing);
    rec.kind = cfg.kind().to_string();
    rec.launch_nonce = state::new_nonce();
    rec.debug = debug;
    match watch {
        Watch::Off => {}
        Watch::Jmx => {
            if !adapter.monitorable(cfg) {
                return Err(format!("Monitoring is not supported for {} configurations.", crate::model::type_label(cfg.kind())));
            }
            rec.monitor_port = Some(adapter.own_jmx_port(cfg).unwrap_or_else(|| crate::monitor::free_port(project, cfg)));
        }
        Watch::Network => {
            if !adapter.net_monitorable(cfg) {
                return Err(format!("The network monitor is not supported for {} configurations.", crate::model::type_label(cfg.kind())));
            }
            rec.net_port = Some(crate::monitor::free_port(project, cfg));
        }
    }
    let variant = match (rec.monitor_port, rec.net_port) {
        (Some(p), _) => Some(Variant::monitor(debug, p)),
        (None, Some(p)) => Some(Variant::network(debug, p)),
        _ => None,
    };
    st.upsert(rec);
    st.save();
    let ctx = LaunchCtx {
        ide_id: ide_id.clone(),
        workspace_folder_name: root.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string(),
        root: root.clone(),
        platform: platform::current(),
    };
    // `prepareLaunch` work on the machine (Spring Boot: recompute the classpath). A failure is
    // reported and the stored configuration runs.
    let prepared = match adapter.prepare(project, cfg, &ctx) {
        Ok(c) => c,
        Err(e) => {
            log(LogLevel::Warn, &e);
            host::notify(openidea_plugin::NotificationLevel::Warning, "Run Configurations", &e);
            None
        }
    };
    let cfg = prepared.as_ref().unwrap_or(cfg);
    if cfg.kind() == "docker" {
        // The container this run attaches to (after the auto-relink), for a later re-attach.
        if let Some(r) = st.get_mut(config_id) {
            r.container = cfg.opt_str("containerId").trim().to_string();
        }
        st.save();
    }
    // The script leaves out a debug branch that cannot be built: its reason is the start's error.
    let branch = match variant {
        Some(v) => Some(adapter.variant_launch(cfg, &ctx, v).unwrap_or_else(|| Err("Monitoring is not supported for this configuration.".into()))),
        None if debug && debugger.is_some_and(DebugKind::listens) => adapter.debug_launch(cfg, &ctx),
        None => None,
    };
    if let Some(Err(e)) = branch {
        st.remove(config_id);
        st.save();
        return Err(e);
    }
    env_files::prefetch(project, cfg, &root);
    if let Err(e) = write_script(cfg, &ide_id, &ctx, false) {
        st.remove(config_id);
        st.save();
        return Err(e);
    }
    launch(&mut st, cfg, &ide_id, &ctx)
}

/// Asks the host to start the (already written) configuration. When the IDE does not list it yet
/// (`NotFound`) the record goes and the error is the [`unlisted::error`] marker: the caller shows
/// one reload hint per start request. The plugin never reloads the IDE's list itself (that
/// re-enters this busy plugin and deadlocks the host).
fn launch(st: &mut RunState, cfg: &RunConfig, ide_id: &str, ctx: &LaunchCtx) -> Result<String, String> {
    let config_id = cfg.id();
    let debug = st.get(config_id).is_some_and(|r| r.debug);
    let monitored = st.get(config_id).and_then(|r| r.monitor_port);
    let net_port = st.get(config_id).and_then(|r| r.net_port);
    if let Some(r) = st.get_mut(config_id) {
        r.phase = RunPhase::Starting;
    }
    st.save();
    let kind = adapters::adapter(cfg.kind()).and_then(|a| a.debugger(cfg)).filter(|_| debug);
    // npm: the host starts js-debug, which launches the script. The others run the script's
    // debug branch; the host attaches no debugger to a run the plugin starts.
    let (args, options) = match kind {
        // A monitored run takes the script's start-time branch (JMX, and the agent when debugged).
        _ if monitored.is_some() || net_port.is_some() => (vec![DEBUG_ARG.to_string()], RunStartOptions { debug: false, output_mode: None }),
        Some(DebugKind::Node) => (vec![], RunStartOptions { debug: true, output_mode: None }),
        Some(_) => (vec![DEBUG_ARG.to_string()], RunStartOptions { debug: false, output_mode: None }),
        None => (vec![], RunStartOptions { debug: false, output_mode: None }),
    };
    match host::start_run_with_options(ide_id, &args, &options) {
        Ok(op) => {
            if let Some(k) = kind.filter(|k| k.listens()) {
                host::notify(openidea_plugin::NotificationLevel::Info, TITLE, &listen_hint(cfg.name(), k));
            }
            if let Some(r) = st.get_mut(config_id) {
                r.op_id = op.clone();
                r.instance_id = state::instance_id();
            }
            st.save();
            claim_op(st, config_id, &op, true);
            arm_heartbeat();
            if let Some(port) = monitored {
                crate::monitor::attach(&ctx.root, cfg, port);
            }
            if let Some(port) = net_port {
                crate::netmon::attach(&ctx.root, cfg, port);
            }
            crate::httpview::begin(&ctx.root, cfg, &op);
            start_watcher(cfg, ide_id, ctx, st);
            Ok(op)
        }
        Err(Error::NotFound(_)) => {
            st.remove(config_id);
            st.save();
            Err(unlisted::error(config_id, cfg.name()))
        }
        Err(e) => {
            st.remove(config_id);
            st.save();
            Err(e.to_string())
        }
    }
}

/// What the user is told after the tree's Debug started a run that listens for a debugger.
pub(crate) fn listen_hint(name: &str, kind: DebugKind) -> String {
    let auto = "Or start it with the IDE's own Debug action (Run widget), which attaches by itself.";
    match kind {
        DebugKind::Jvm { port } => format!(
            "\"{name}\" starts with JDWP listening on 127.0.0.1:{port}. Breakpoints work once the debugger attaches: Run > Attach to Process and pick this JVM, or a Remote JVM Debug configuration on that port."
        ),
        DebugKind::Python { port } => format!(
            "\"{name}\" starts under debugpy listening on 127.0.0.1:{port} (debugpy must be installed in its interpreter: pip install debugpy). Attach a Python remote debug configuration to that port. {auto}"
        ),
        DebugKind::Go { port } => format!(
            "\"{name}\" starts under Delve (dlv, headless) listening on 127.0.0.1:{port}. Attach a Go Remote configuration to that port. {auto}"
        ),
        DebugKind::Node => format!("\"{name}\" starts under the JavaScript debugger."),
    }
}

/// `config_id` (of the state `st`) just got the host op id `op`. Host op ids are only unique
/// within one host process: every other record holding `op` loses it, and when `fresh_launch`
/// reveals a restarted host ([`state::note_op_seq`]) so does every record of an earlier plugin
/// instance (M1). Other open projects are checked too.
fn claim_op(st: &mut RunState, config_id: &str, op: &str, fresh_launch: bool) {
    let restarted = fresh_launch && state::note_op_seq(op);
    let me = state::instance_id();
    let stale = |r: &RunRecord| {
        let holds = r.op_id == op || r.watch_op_id.as_deref() == Some(op) || r.run_id.as_deref() == Some(op);
        holds || (restarted && r.instance_id != me && !r.op_id.is_empty())
    };
    let mut changed = false;
    for r in st.records.iter_mut().filter(|r| r.config_id != config_id) {
        if stale(r) {
            changed |= r.forget_op();
        }
    }
    if changed {
        log(LogLevel::Info, &format!("op {op} was reissued by the host; older records no longer match it"));
        st.save();
    }
    for p in host::projects().unwrap_or_default() {
        let Ok(root) = p.root() else { continue };
        if root == st.root() {
            continue;
        }
        let mut other = RunState::load(&root);
        let mut changed = false;
        for r in other.records.iter_mut().filter(|r| stale(r)) {
            changed |= r.forget_op();
        }
        if changed {
            other.save();
        }
    }
}

/// A configuration whose process is (or may still be) up is not started a second time.
pub(crate) fn refuse_busy(st: &RunState, config_id: &str) -> Result<(), String> {
    match st.get(config_id) {
        Some(r) if r.is_active() => Err("already running".into()),
        Some(r) if r.is_detached() => Err(DETACHED_RUN_HINT.into()),
        _ => Ok(()),
    }
}

/// Key of the terminal session of a configuration.
pub fn terminal_key(ide_id: &str) -> String {
    format!("rcm:{ide_id}")
}

pub(crate) fn open_terminal(key: &str, title: &str, cmd: &Command) -> Result<String, Error> {
    #[cfg(test)]
    crate::util::calls::record_terminal((key.into(), title.into(), cmd.program.clone(), cmd.args.clone()));
    host::open_terminal_session(key, title, cmd)
}

/// Runs `config_id` in a terminal session instead of the Run tool window (the fallback for
/// configurations the IDE has not listed): the launch script is written as for a run and the
/// platform shell runs it in a Terminal tab. Returns the session's operation id.
pub fn run_in_terminal(project: &Project, config_id: &str) -> Result<String, String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let mut st = RunState::load(&root);
    refuse_busy(&st, config_id)?;
    let file = match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f,
        Loaded::Missing => return Err("no run.json".into()),
        Loaded::Broken { error, .. } => return Err(error),
    };
    let (configs, _) = file.configs();
    let ide_id = ids::ide_ids(&configs)
        .into_iter()
        .find(|(c, _)| c == config_id)
        .map(|(_, i)| i)
        .ok_or_else(|| format!("unknown configuration {config_id}"))?;
    let cfg = configs.iter().find(|c| c.id() == config_id).ok_or_else(|| format!("unknown configuration {config_id}"))?;
    if adapters::adapter(cfg.kind()).is_none() {
        return Err(adapters::unsupported_message(cfg.kind()));
    }
    let p = platform::current();
    let ctx = LaunchCtx {
        ide_id: ide_id.clone(),
        workspace_folder_name: root.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string(),
        root: root.clone(),
        platform: p,
    };
    env_files::prefetch(project, cfg, &root);
    // The record (with the launch nonce the script writes into the pid file) comes first.
    let mut rec = RunRecord::new(config_id, &ide_id, RunPhase::Running);
    rec.kind = cfg.kind().to_string();
    rec.terminal = true;
    rec.launch_nonce = state::new_nonce();
    st.upsert(rec);
    st.save();
    let opened = write_script(cfg, &ide_id, &ctx, false).and_then(|script| {
        let title: String = cfg.name().chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
        let title = if title.trim().is_empty() { ide_id.clone() } else { title };
        let cmd = Command::new(p.shell_program()).args(p.launcher_args(&script));
        open_terminal(&terminal_key(&ide_id), &title, &cmd).map_err(|e| e.to_string())
    });
    let op = match opened {
        Ok(op) => op,
        Err(e) => {
            st.remove(config_id);
            st.save();
            return Err(e);
        }
    };
    if let Some(r) = st.get_mut(config_id) {
        r.op_id = op.clone();
    }
    st.save();
    // A terminal session of the same key keeps its op id: not a fresh issue of the counter.
    claim_op(&mut st, config_id, &op, false);
    arm_heartbeat();
    Ok(op)
}

/// Starts the `<ide-id>.watch` run next to the main run when the adapter has a watch launch.
fn start_watcher(cfg: &RunConfig, ide_id: &str, ctx: &LaunchCtx, st: &mut RunState) {
    let Some(adapter) = adapters::adapter(cfg.kind()) else { return };
    if adapter.watch_launch(cfg, ctx).is_none() {
        return;
    }
    let watch_id = format!("{ide_id}.watch");
    let started = write_script(cfg, ide_id, ctx, true)
        .and_then(|_| host::start_run_with_options(&watch_id, &[], &RunStartOptions { debug: false, output_mode: None }).map_err(|e| e.to_string()));
    match started {
        Ok(op) => {
            if let Some(r) = st.get_mut(cfg.id()) {
                r.watch_op_id = Some(op.clone());
            }
            st.save();
            claim_op(st, cfg.id(), &op, true);
        }
        Err(e) => log(LogLevel::Warn, &format!("watcher of {} not started: {e}", cfg.id())),
    }
}

/// Marks `r` as `Stopping` with its stop deadline.
fn mark_stopping(r: &mut RunRecord) {
    if r.phase != RunPhase::Stopping {
        r.before_stop = Some(r.phase);
    }
    r.phase = RunPhase::Stopping;
    r.stop_deadline_ms = Some(now_ms() + u64::from(STOP_TIMEOUT_MS));
}

/// Arms [`STOP_TIMER`] for the earliest stop deadline of all open projects, or cancels it when no
/// stop is pending.
pub(crate) fn arm_stop_timer() {
    let next = host::projects()
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.root().ok())
        .flat_map(|root| RunState::load(&root).records)
        .filter(|r| r.phase == RunPhase::Stopping)
        .filter_map(|r| r.stop_deadline_ms)
        .min();
    match next {
        Some(at) => {
            let after = u32::try_from(at.saturating_sub(now_ms())).unwrap_or(u32::MAX).clamp(250, STOP_TIMEOUT_MS);
            if let Err(e) = host::schedule(STOP_TIMER, after) {
                log(LogLevel::Warn, &format!("stop timeout timer: {e}"));
            }
        }
        None => host::cancel_schedule(STOP_TIMER),
    }
}

/// The configuration's name for messages (its id when run.json cannot be read).
fn config_name(project: &Project, config_id: &str) -> String {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f.find(config_id).map(|c| c.name().to_string()),
        _ => None,
    }
    .unwrap_or_else(|| config_id.to_string())
}

fn warn_user(body: &str) {
    log(LogLevel::Warn, body);
    host::notify(openidea_plugin::NotificationLevel::Warning, TITLE, body);
}

fn detached_message(name: &str) -> String {
    format!("Couldn't stop \"{name}\": OpenIDEA no longer links this run to the plugin (the plugin was reloaded). {RUN_WINDOW_HINT}")
}

fn stop_quiet(op: &str) -> Result<(), Error> {
    #[cfg(test)]
    if let Some(e) = crate::util::calls::take_stop_error() {
        return Err(e);
    }
    host::stop_run(op)
}

/// Stops the run. A record that never got a run (empty op id: preparing, or left over by an
/// interrupted start) is dropped from the state. A run the host no longer knows (`NotFound`, or the
/// real host's `Invalid` for an id it rejects) is never dropped without an exit: the host lost it
/// when it reloaded the plugin, the process may still be alive, so it becomes `Detached` with a
/// warning. A terminal run gets Ctrl-C. A run that does not exit within 15 s is `Running` again.
pub fn stop(project: &Project, config_id: &str) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let mut st = RunState::load(&root);
    // Stop on the root of a dependency chain that is still starting cancels the chain (also one
    // that got stuck: the way out of it).
    let cancelled = super::orchestrator::cancel(&root, config_id);
    if cancelled {
        st = RunState::load(&root);
    }
    let Some(rec) = st.get(config_id).cloned() else {
        return if cancelled { Ok(()) } else { Err("not running".into()) };
    };
    if rec.is_pending() || rec.op_id.is_empty() {
        // A queued or skipped placeholder, or a start that never reached the host: dropping it
        // cancels the wait.
        st.remove(config_id);
        st.save();
        return Ok(());
    }
    let stopped = if rec.terminal {
        host::write_terminal(&terminal_key(&rec.ide_id), "\u{3}")
    } else {
        if let Some(w) = &rec.watch_op_id {
            let _ = stop_quiet(w);
        }
        stop_quiet(&rec.op_id)
    };
    match stopped {
        Ok(()) => {
            if let Some(r) = st.get_mut(config_id) {
                mark_stopping(r);
                // The host still has the run (a crash restart, not a reload): it reports the exit.
                r.control = None;
            }
            st.save();
            arm_stop_timer();
            if rec.kind == "docker" {
                stop_container(project, config_id, &rec);
            }
            Ok(())
        }
        Err(e) if matches!(e, Error::NotFound(_) | Error::Invalid(_)) && rec.control.is_some() => {
            // A re-attached run: the plugin stops it itself.
            let control = rec.control.clone().unwrap_or(state::Control::Docker { id: String::new() });
            match reattach::stop_controlled(project, &config_name(project, config_id), &control)? {
                true => {
                    st.remove(config_id);
                    st.save();
                    arm_stop_timer();
                }
                false => {
                    if let Some(r) = st.get_mut(config_id) {
                        mark_stopping(r);
                    }
                    st.save();
                    arm_stop_timer();
                    reattach::schedule_poll(&root);
                }
            }
            Ok(())
        }
        Err(e) if matches!(e, Error::NotFound(_) | Error::Invalid(_)) => {
            log(LogLevel::Info, &format!("stop of {config_id}: {e}; the host lost the run, detached"));
            if let Some(r) = st.get_mut(config_id) {
                r.phase = RunPhase::Detached;
                r.restart_pending = false;
            }
            st.save();
            warn_user(&detached_message(&config_name(project, config_id)));
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Docker: the script's `finally` / trap runs `docker stop`, but the host stops a run on Windows
/// with a forced `taskkill /T /F`, which skips it, and the container would keep running. So after
/// the host was asked to stop the run, the plugin stops the container itself (under a task; a
/// container that already stopped answers at once).
fn stop_container(project: &Project, config_id: &str, rec: &RunRecord) {
    let id = reattach::container_of(project, rec);
    if id.is_empty() {
        return;
    }
    let name = config_name(project, config_id);
    if let Err(e) = reattach::stop_controlled(project, &name, &state::Control::Docker { id }) {
        warn_user(&format!("\"{name}\": {e}"));
    }
}

/// Removes a `Detached` record (the user stopped the run in the Run tool window, or does not care).
pub fn forget(project: &Project, config_id: &str) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let mut st = RunState::load(&root);
    if st.get(config_id).is_some_and(RunRecord::is_detached) {
        st.remove(config_id);
        st.save();
    }
    Ok(())
}

/// [`STOP_TIMER`] fired: every run still `Stopping` past its deadline did not exit and gets its
/// phase back (a record of an earlier version without a deadline counts as overdue).
fn stop_timed_out() {
    let now = now_ms();
    for p in host::projects().unwrap_or_default() {
        let Ok(root) = p.root() else { continue };
        let mut st = RunState::load(&root);
        let mut overdue = Vec::new();
        for rec in st.records.iter_mut().filter(|r| r.phase == RunPhase::Stopping && r.stop_deadline_ms.is_none_or(|d| d <= now)) {
            rec.phase = rec.before_stop.take().unwrap_or(RunPhase::Running);
            rec.restart_pending = false;
            rec.stop_deadline_ms = None;
            overdue.push(rec.config_id.clone());
        }
        if overdue.is_empty() {
            continue;
        }
        st.save();
        for id in overdue {
            warn_user(&format!("Couldn't stop \"{}\": it did not exit within {} s. {RUN_WINDOW_HINT}", config_name(&p, &id), STOP_TIMEOUT_MS / 1000));
        }
    }
    arm_stop_timer();
}

/// Stops and starts again once the host reports the exit.
pub fn restart(project: &Project, config_id: &str) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let mut st = RunState::load(&root);
    // A detached run is stopped through the host first, like a live one: after a crash restart
    // the host still has it; after a reload Stop leaves it detached with the hint.
    let (terminal, debug, watch) = match st.get_mut(config_id) {
        Some(r) if r.is_up() => {
            r.restart_pending = true;
            (r.terminal, r.debug, Watch::of(r))
        }
        _ => return start(project, config_id).map(|_| ()),
    };
    st.save();
    stop(project, config_id)?;
    // The record went (a start that never reached the host, or a re-attached run the plugin
    // stopped itself): nothing will exit, start right away, the way it ran before (a terminal run
    // stays a terminal run, as `reattach::poll_now` does).
    if RunState::load(&root).get(config_id).is_none() {
        if terminal {
            run_in_terminal(project, config_id)?;
        } else {
            start_with(project, config_id, debug, watch)?;
        }
    }
    Ok(())
}

fn ide_matches(event_config: &str, ide_id: &str) -> bool {
    event_config == ide_id || event_config.rsplit(':').next() == Some(ide_id)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Matched {
    Main,
    Watch,
}

/// The project whose state holds the run an event is about. Matches by op id (main, then watch);
/// the IDE config id is only a fallback for a record that has no op id yet, or a `Detached` one
/// (the host lost its operation id).
fn locate(op_id: &str, config: &str) -> Option<(Project, RunState, String, Matched)> {
    let found: Vec<(Project, RunState)> = host::projects()
        .ok()?
        .into_iter()
        .filter_map(|p| {
            let st = RunState::load(&p.root().ok()?);
            Some((p, st))
        })
        .collect();
    let pick = found.iter().enumerate().find_map(|(i, (_, st))| {
        st.by_op(op_id)
            .map(|r| (i, r.config_id.clone(), Matched::Main))
            .or_else(|| st.by_watch_op(op_id).map(|r| (i, r.config_id.clone(), Matched::Watch)))
    });
    let (i, id, m) = match pick {
        Some(x) => x,
        None => found.iter().enumerate().find_map(|(i, (_, st))| {
            st.records
                .iter()
                .find(|r| (r.op_id.is_empty() || r.is_detached()) && ide_matches(config, &r.ide_id))
                .map(|r| (i, r.config_id.clone(), Matched::Main))
        })?,
    };
    let (p, st) = found.into_iter().nth(i)?;
    Some((p, st, id, m))
}

/// Reacts to host events; malformed events are logged and ignored.
pub fn on_event(event: &Event) {
    match event {
        Event::Timer(id) if id == HEARTBEAT_TIMER => heartbeat(),
        Event::Timer(id) if id == super::orchestrator::CHAIN_TIMER => super::orchestrator::on_timer(),
        Event::Timer(id) if id == STOP_TIMER => stop_timed_out(),
        Event::Timer(id) if id == reattach::CHECK_TIMER || id == reattach::POLL_TIMER => reattach::on_timer(id),
        Event::Other { kind, .. } if kind == "run-started" => match event.run_started() {
            Some(e) => {
                run_started(&e.id, &e.config, e.debug);
                super::orchestrator::poll_all();
            }
            None => log(LogLevel::Warn, "ignoring malformed run-started event"),
        },
        Event::Other { kind, .. } if kind == "run-exited" => match event.run_exited() {
            Some(e) => {
                run_exited(&e.id, &e.config, e.status, e.killed);
                super::orchestrator::poll_all();
            }
            None => log(LogLevel::Warn, "ignoring malformed run-exited event"),
        },
        Event::Other { kind, .. } if kind == "terminal-exited" => match event.terminal_exited() {
            Some(e) => {
                terminal_exited(&e.id, &e.key, e.status, e.closed);
                super::orchestrator::poll_all();
            }
            None => log(LogLevel::Warn, "ignoring malformed terminal-exited event"),
        },
        Event::Other { kind, data } if kind == "run-output" => match serde_json::from_str::<RunOutputEvent>(data) {
            Ok(e) => {
                // Chains only care about phase changes: a chunk that changed nothing polls nothing.
                if run_output(&e) {
                    super::orchestrator::poll_all();
                }
            }
            Err(_) => log(LogLevel::Warn, "ignoring malformed run-output event"),
        },
        _ => {}
    }
}

/// Per-instance memory of the run-output hot path (I3): which project a host run id belongs to (so
/// a chunk reads one project's state, not every project's), and the carried partial line of each
/// run (persisted only with other changes or every [`TAIL_PERSIST_EVERY`] chunks). A new instance
/// starts empty and falls back to the full lookup and the persisted tail.
struct Carried {
    op_id: String,
    text: String,
    chunks: u32,
}

thread_local! {
    static OUTPUT_ROOTS: std::cell::RefCell<std::collections::HashMap<String, String>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static TAILS: std::cell::RefCell<std::collections::HashMap<(String, String), Carried>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The record of `st` a chunk belongs to: by host run id (the op id, as far as known), else by IDE
/// config id. `<ide-id>.watch` output never matches a record's IDE id.
fn output_record(st: &RunState, run_id: &str, config: Option<&str>) -> Option<String> {
    st.records
        .iter()
        .find(|r| !run_id.is_empty() && (r.op_id == run_id || r.run_id.as_deref() == Some(run_id)))
        .or_else(|| {
            let c = config?;
            st.records.iter().find(|r| !r.op_id.is_empty() && ide_matches(c, &r.ide_id))
        })
        .map(|r| r.config_id.clone())
}

/// The project root, state and config id a `run-output` chunk belongs to. A run id seen before
/// reads only its project's state; otherwise every project is searched once.
fn locate_output(run_id: &str, config: Option<&str>) -> Option<(String, RunState, String)> {
    let known = OUTPUT_ROOTS.with(|m| m.borrow().get(run_id).cloned());
    if let Some(root) = known {
        let st = RunState::load(&root);
        if let Some(id) = output_record(&st, run_id, config) {
            return Some((root, st, id));
        }
        OUTPUT_ROOTS.with(|m| m.borrow_mut().remove(run_id));
    }
    for p in host::projects().ok()? {
        let Ok(root) = p.root() else { continue };
        let st = RunState::load(&root);
        if let Some(id) = output_record(&st, run_id, config) {
            if !run_id.is_empty() {
                OUTPUT_ROOTS.with(|m| m.borrow_mut().insert(run_id.to_string(), root.clone()));
            }
            return Some((root, st, id));
        }
    }
    None
}

/// The carried partial line of a run of this instance (`None`: use the persisted one).
fn take_carried(root: &str, cfg_id: &str, op_id: &str) -> Option<Carried> {
    TAILS.with(|t| t.borrow_mut().remove(&(root.to_string(), cfg_id.to_string()))).filter(|c| c.op_id == op_id)
}

fn put_carried(root: &str, cfg_id: &str, c: Carried) {
    TAILS.with(|t| t.borrow_mut().insert((root.to_string(), cfg_id.to_string()), c));
}

/// The carried partial line of a run as the output scan sees it (memory first, then storage).
#[cfg(test)]
pub(crate) fn carried_tail(root: &str, cfg_id: &str) -> String {
    let rec = RunState::load(root).get(cfg_id).cloned().unwrap();
    TAILS.with(|t| t.borrow().get(&(root.to_string(), cfg_id.to_string())).filter(|c| c.op_id == rec.op_id).map(|c| c.text.clone())).unwrap_or(rec.tail)
}

/// The carried partial line of a chatty run is written to storage at most every this many chunks
/// (and with every other change of the record); in between it lives in memory.
pub(crate) const TAIL_PERSIST_EVERY: u32 = 32;

/// Keeps at most `TAIL_MAX` bytes of the text after the last newline.
fn partial_line(text: &str) -> String {
    let line = text.rsplit('\n').next().unwrap_or("");
    let mut from = line.len().saturating_sub(TAIL_MAX);
    while !line.is_char_boundary(from) {
        from += 1;
    }
    line[from..].to_string()
}

/// Scans a chunk of a run's output. `true` when the record's phase changed (chains then re-check).
fn run_output(e: &RunOutputEvent) -> bool {
    if e.text.is_empty() {
        return false;
    }
    let Some((root, mut st, cfg_id)) = locate_output(&e.run_id, e.config_id.as_deref()) else { return false };
    let Some(rec) = st.get_mut(&cfg_id) else { return false };
    if rec.kind == "http-request" {
        // Keyed by the operation (`start`'s id, also `run-exited`'s): the host names the output by
        // its own run id (`run-<n>`), which the record was found by or not at all.
        crate::httpview::output(&root, &cfg_id, &rec.op_id, &e.stream, &e.text);
    }
    if (rec.is_detached() || rec.control.is_some()) && rec.op_id == e.run_id {
        heal(rec, &e.run_id);
        st.save();
        return true;
    }
    // Only a live run is scanned: output flushed after the exit (or in the same batch) must not
    // revive an exited `Failed` record; `Queued`, `Stopping` and the rest are not scanned either.
    if rec.exit_status.is_some() || !matches!(rec.phase, RunPhase::Starting | RunPhase::Running | RunPhase::Rebuilding | RunPhase::Failed) {
        return false;
    }
    // The final response's headers are read: the rest is body, never scanned.
    if rec.http_status_final {
        return false;
    }
    let phase = rec.phase;
    let (failure, ready_set, rebuild) = (ready::failure_for(&rec.kind), ready::ready_for(&rec.kind), ready::rebuild_for(&rec.kind));
    let http = rec.kind == "http-request";
    let cache_hint = !rec.config_cache_offered && config_cache::applies_to(&rec.kind);
    // Nothing this chunk could change (a kind without patterns, e.g. custom-command): no work.
    let scanned = (phase != RunPhase::Failed && !failure.is_empty())
        || !ready_set.is_empty()
        || (matches!(phase, RunPhase::Running | RunPhase::Failed) && !rebuild.is_empty())
        || http
        || cache_hint;
    if !scanned {
        return false;
    }
    let (carried, chunks) = match take_carried(&root, &cfg_id, &rec.op_id) {
        Some(c) => (c.text, c.chunks),
        None => (rec.tail.clone(), 0),
    };
    let text = format!("{carried}{}", e.text);
    // Failure beats ready beats rebuild, as in the VS Code extension.
    let matched = if phase != RunPhase::Failed && ready::signals(&text, failure) {
        Some(RunPhase::Failed)
    } else if ready::signals(&text, ready_set) {
        Some(RunPhase::Running)
    } else if matches!(phase, RunPhase::Running | RunPhase::Failed) && ready::signals(&text, rebuild) {
        Some(RunPhase::Rebuilding)
    } else {
        None
    };
    let before = rec.clone();
    if http {
        rec.http_status_final = ready::scan_http(&text, &mut rec.http_status, &mut rec.http_in_headers);
    }
    if let Some(p) = matched {
        rec.phase = p;
        if p != RunPhase::Failed {
            rec.exit_status = None;
        }
    }
    // The Gradle configuration cache hint: once per run, whatever else this chunk signals.
    let offer = cache_hint && config_cache::matches(&text);
    if offer {
        rec.config_cache_offered = true;
    }
    // A consumed match must not fire again from the carried-over line.
    // (An HTTP status is only recorded, so re-reading the partial line is harmless.)
    let tail = if matched.is_some() && !http { String::new() } else { partial_line(&text) };
    let chunks = chunks + 1;
    // Storage is written for a real change; the tail alone only every few chunks.
    let persist = *rec != before || chunks >= TAIL_PERSIST_EVERY;
    if persist {
        rec.tail = tail.clone();
    }
    let changed_phase = rec.phase != phase;
    put_carried(&root, &cfg_id, Carried { op_id: rec.op_id.clone(), text: tail, chunks: if persist { 0 } else { chunks } });
    if persist {
        st.save();
    }
    if offer {
        if let Some(project) = crate::launch::scripts::project_for(&root) {
            config_cache::offer(&project, &cfg_id);
        }
    }
    changed_phase
}

/// The host just named the operation of a `Detached` or re-attached record: it still tracks the
/// run (the instance was restarted after a crash, not reloaded), so the plugin controls it through
/// the host again.
fn heal(r: &mut RunRecord, op_id: &str) {
    if (r.is_detached() || r.control.is_some()) && !op_id.is_empty() && r.op_id == op_id {
        if r.is_detached() {
            r.phase = RunPhase::Running;
        }
        r.control = None;
        r.instance_id = state::instance_id();
    }
}

fn run_started(id: &str, config: &str, debug: bool) {
    let Some((_, mut st, cfg_id, m)) = locate(id, config) else { return };
    if m == Matched::Watch {
        return;
    }
    if let Some(r) = st.get_mut(&cfg_id) {
        if r.is_detached() && r.op_id != id {
            // Another run of the same configuration (started from the IDE): not ours.
            return;
        }
        heal(r, id);
        r.run_id = Some(id.to_string());
        r.debug |= debug;
        // With run.output the output scan decides when it is running. Docker has nothing to scan
        // for: an attached container that started is up (VS Code took it from the container state).
        if r.phase == RunPhase::Starting && (!caps::granted("run.output") || r.kind == "docker") {
            r.phase = RunPhase::Running;
        }
    }
    st.save();
}

/// Exit status shown for a run whose curl exited 0 but got an HTTP error (curl's own `--fail` code).
const HTTP_ERROR_EXIT: i32 = 22;

fn run_exited(id: &str, config: &str, status: Option<i32>, killed: bool) {
    let Some((project, mut st, cfg_id, m)) = locate(id, config) else { return };
    if m == Matched::Watch {
        if let Some(r) = st.get_mut(&cfg_id) {
            r.watch_op_id = None;
        }
        st.save();
        return;
    }
    let Some(rec) = st.get(&cfg_id).cloned() else { return };
    if let Some(w) = &rec.watch_op_id {
        let _ = stop_quiet(w);
    }
    if rec.kind == "http-request" {
        if let Ok(root) = project.root() {
            crate::httpview::finish(&root, &cfg_id, id, status);
        }
    }
    // An HTTP error answer ends curl with 0; the run still failed.
    let http_error = rec.kind == "http-request" && rec.http_status.is_some_and(|s| s >= 400);
    let failed = !killed && (status.is_some_and(|s| s != 0) || (http_error && status == Some(0)));
    let status = if failed && status == Some(0) { Some(HTTP_ERROR_EXIT) } else { status };
    // Killed from the IDE's Run tool window on Windows: the forced kill skipped the script's
    // `finally`, so the container is still up (the plugin's own Stop stopped it already).
    if killed && rec.kind == "docker" && rec.phase != RunPhase::Stopping && platform::current().is_windows() {
        stop_container(&project, &cfg_id, &rec);
    }
    if rec.restart_pending {
        st.remove(&cfg_id);
        st.save();
        if rec.phase == RunPhase::Stopping {
            arm_stop_timer();
        }
        if let Err(e) = start_with(&project, &cfg_id, rec.debug, Watch::of(&rec)) {
            log(LogLevel::Warn, &format!("restart of {cfg_id} failed: {e}"));
        }
        return;
    }
    if failed {
        if let Some(r) = st.get_mut(&cfg_id) {
            r.phase = RunPhase::Failed;
            r.exit_status = status;
            r.watch_op_id = None;
        }
    } else {
        st.remove(&cfg_id);
    }
    st.save();
    if rec.phase == RunPhase::Stopping {
        arm_stop_timer();
    }
}

/// A terminal run ended: like a run exit. Closing the tab, or an exit after Stop (Ctrl-C), is not
/// a failure.
fn terminal_exited(id: &str, key: &str, status: Option<i32>, closed: bool) {
    let Some((project, mut st, cfg_id, _)) = locate(id, key) else { return };
    let Some(rec) = st.get(&cfg_id).cloned().filter(|r| r.terminal) else { return };
    st.remove(&cfg_id);
    if rec.phase == RunPhase::Stopping {
        st.save();
        arm_stop_timer();
    }
    if rec.restart_pending {
        st.save();
        if let Err(e) = run_in_terminal(&project, &cfg_id) {
            log(LogLevel::Warn, &format!("restart of {cfg_id} in a terminal failed: {e}"));
        }
        return;
    }
    let killed = closed || rec.phase == RunPhase::Stopping;
    if !killed && status.is_some_and(|s| s != 0) {
        let mut failed = rec;
        failed.phase = RunPhase::Failed;
        failed.exit_status = status;
        st.upsert(failed);
    }
    st.save();
}

fn heartbeat() {
    let Ok(projects) = host::projects() else { return };
    let any = projects.iter().any(|p| p.root().is_ok_and(|r| !RunState::load(&r).records.is_empty()));
    if any {
        arm_heartbeat();
    }
    // Same-instance activation (idle reclaim): a pending stop keeps its timeout.
    arm_stop_timer();
}

/// Activation: subscribe to run events and drop records of a previous IDE session.
pub fn on_activate() {
    let mut kinds = vec![EventKind::RunStarted, EventKind::RunExited, EventKind::TerminalExited, EventKind::Scheduled];
    if caps::granted("run.output") {
        kinds.push(EventKind::RunOutput);
    }
    for k in kinds {
        if let Err(e) = host::subscribe(k) {
            log(LogLevel::Warn, &format!("subscribe {k:?}: {e}"));
        }
    }
    crate::launch::env_files::drop_legacy_cache();
    let fresh = state::read_heartbeat().is_some_and(|hb| now_ms().saturating_sub(hb) <= state::STALE_MS);
    if !fresh {
        // Every project's records, including those of projects that are not open now.
        for key in host::storage::keys("runs/").unwrap_or_default().into_iter().chain(host::storage::keys("orch/").unwrap_or_default()) {
            let _ = host::storage::delete(&key);
        }
        return;
    }
    // The host dropped this plugin's timers if it reloaded it: chains get theirs back (a chain
    // whose delay or timeout passed meanwhile moves on as soon as it fires).
    super::orchestrator::rearm();
    let Ok(projects) = host::projects() else { return };
    let me = state::instance_id();
    for p in &projects {
        let Ok(root) = p.root() else { continue };
        let mut st = RunState::load(&root);
        let now = now_ms();
        let before = st.clone();
        // A start that never reached the host (no op id) for this long was interrupted (the
        // instance was dropped mid-call): nothing will ever update it. Chain placeholders stay.
        st.records.retain(|r| !(r.op_id.is_empty() && !r.is_pending() && now.saturating_sub(r.started_ms) > LEFTOVER_MS));
        // A run of an earlier instance: the host dropped that instance's operations (runs and
        // terminal sessions) when it reloaded the plugin, so no exit will come and Stop cannot
        // reach it. The process may still be alive.
        for r in st.records.iter_mut().filter(|r| !r.op_id.is_empty() && r.instance_id != me && r.is_active()) {
            log(LogLevel::Info, &format!("run of {} belongs to an earlier plugin instance; detached", r.config_id));
            r.phase = RunPhase::Detached;
            r.stop_deadline_ms = None;
            r.restart_pending = false;
            // Re-attached by an earlier instance: checked again like any detached run.
            r.control = None;
        }
        if st != before {
            st.save();
        }
        // Liveness is checked by a timer, never here (activation must stay cheap).
        reattach::schedule_check(&root);
    }
    let any = projects.iter().any(|p| p.root().is_ok_and(|r| !RunState::load(&r).records.is_empty()));
    if any {
        arm_heartbeat();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::scripts::execution_list;
    use openidea_plugin::mock::MockHost;
    use serde_json::json;

    const ROOT: &str = "/p";

    fn setup() -> (MockHost, Project) {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
        host.set_project_root(Some(ROOT));
        caps::set(&["process:sh".to_string()]);
        let cc = |id: &str| {
            json!({"id":id,"name":id,"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false}})
        };
        let text = json!({"version":"1.1.0","configurations":[cc("a"),cc("b")]}).to_string();
        host.add_file(".vscode/run.json", &text);
        let project = host.invocation().project().expect("project");
        host.set_execution_configurations(execution_list(&project));
        (host, project)
    }

    fn ev(kind: &str, data: serde_json::Value) -> Event {
        Event::Other { kind: kind.into(), data: data.to_string() }
    }

    fn exited(op: &str, cfg: &str, status: i32, killed: bool) -> Event {
        ev("run-exited", json!({"id":op,"config":cfg,"status":status,"killed":killed}))
    }

    #[test]
    fn start_records_and_launches() {
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        let runs = host.configuration_runs();
        assert_eq!(runs[0].1, "rcm-a");
        assert_eq!(runs[0].0, op);
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!(rec.phase, RunPhase::Starting);
        assert_eq!(rec.op_id, op);
    }

    #[test]
    fn double_start_refused() {
        let (host, project) = setup();
        start(&project, "a").unwrap();
        assert_eq!(start(&project, "a").unwrap_err(), "already running");
        assert_eq!(host.configuration_runs().len(), 1);
    }

    #[test]
    fn started_event_marks_running_by_op_and_by_ide_id() {
        let (_h, project) = setup();
        caps::set(&["process:sh".to_string()]);
        let op = start(&project, "a").unwrap();
        on_event(&ev("run-started", json!({"id":op,"config":"plugin:x:rcm-a","debug":false})));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.run_id.as_deref()), (RunPhase::Running, Some(op.as_str())));
        let op_b = start(&project, "b").unwrap();
        // A foreign op id of the same config does not touch a record that has its own op id.
        on_event(&ev("run-started", json!({"id":"zzz","config":"rcm-b","debug":false})));
        let rec = RunState::load(ROOT).get("b").cloned().unwrap();
        assert_eq!((rec.phase, rec.op_id.as_str(), rec.run_id), (RunPhase::Starting, op_b.as_str(), None));
        on_event(&exited("zzz", "rcm-b", 1, false));
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Starting);
        // Fallback applies to a record without op id yet.
        let mut st = RunState::load(ROOT);
        st.get_mut("b").unwrap().op_id.clear();
        st.save();
        on_event(&ev("run-started", json!({"id":"zzz","config":"rcm-b","debug":false})));
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Running);
    }

    #[test]
    fn run_output_capability_keeps_starting() {
        let (_h, project) = setup();
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        let op = start(&project, "a").unwrap();
        on_event(&ev("run-started", json!({"id":op,"config":"rcm-a","debug":false})));
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Starting);
    }

    #[test]
    fn docker_is_running_on_run_started_even_with_run_output() {
        let (_h, project) = setup();
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        let mut st = RunState::load(ROOT);
        let mut rec = RunRecord::new("a", "rcm-a", RunPhase::Starting);
        rec.op_id = "op1".into();
        rec.kind = "docker".into();
        st.upsert(rec);
        st.save();
        let _ = &project;
        on_event(&ev("run-started", json!({"id":"op1","config":"rcm-a","debug":false})));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!(rec.phase, RunPhase::Running);
        assert!(super::super::orchestrator::is_ready(&rec), "a dependency on it proceeds");
        // Other kinds without patterns keep the Starting spinner (output decides).
        for kind in ["custom-command", "http-request"] {
            let mut st = RunState::load(ROOT);
            let r = st.get_mut("a").unwrap();
            r.phase = RunPhase::Starting;
            r.kind = kind.into();
            r.run_id = None;
            st.save();
            on_event(&ev("run-started", json!({"id":"op1","config":"rcm-a","debug":false})));
            assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Starting, "{kind}");
        }
    }

    #[test]
    fn exit_removes_record_and_stops_watch() {
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        let watch = host::start_run_with_options("rcm-a", &[], &RunStartOptions::default()).unwrap();
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().watch_op_id = Some(watch.clone());
        st.save();
        on_event(&exited(&op, "rcm-a", 0, false));
        assert!(RunState::load(ROOT).records.is_empty());
        assert_eq!(host.stopped_runs(), vec![watch]);
    }

    #[test]
    fn failed_exit_keeps_failed_record_until_dropped() {
        let (_h, project) = setup();
        let op = start(&project, "a").unwrap();
        on_event(&exited(&op, "rcm-a", 3, false));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.exit_status), (RunPhase::Failed, Some(3)));
        // A failed record does not block a new start.
        start(&project, "a").unwrap();
        // Killed or clean exits leave nothing.
        let op2 = RunState::load(ROOT).get("a").unwrap().op_id.clone();
        on_event(&exited(&op2, "rcm-a", 143, true));
        assert!(RunState::load(ROOT).records.is_empty());
    }

    #[test]
    fn output_failure_of_a_live_run_blocks_a_second_start() {
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().phase = RunPhase::Failed;
        st.save();
        assert_eq!(start(&project, "a").unwrap_err(), "already running");
        assert!(!st.drop_failed(), "a live failure is not dropped");
        restart(&project, "a").unwrap();
        assert_eq!(host.stopped_runs(), vec![op]);
        assert_eq!(host.configuration_runs().len(), 1);
    }

    #[test]
    fn restart_starts_again_after_exit() {
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        restart(&project, "a").unwrap();
        assert_eq!(host.stopped_runs(), vec![op.clone()]);
        assert!(RunState::load(ROOT).get("a").unwrap().restart_pending);
        on_event(&exited(&op, "rcm-a", 0, true));
        assert_eq!(host.configuration_runs().len(), 2);
        assert_eq!(host.stopped_runs().len(), 1);
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert!(!rec.restart_pending);
        assert_ne!(rec.op_id, op);
    }

    #[test]
    fn stop_sets_stopping_and_unknown_run_is_detached() {
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        stop(&project, "a").unwrap();
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Stopping);
        assert_eq!(host.stopped_runs(), vec![op]);

        let mut st = RunState::load(ROOT);
        let mut ghost = RunRecord::new("b", "rcm-b", RunPhase::Running);
        ghost.op_id = "never-started".into();
        st.upsert(ghost);
        st.save();
        stop(&project, "b").unwrap();
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Detached, "never dropped without an exit");
        assert_eq!(warnings(&host).len(), 1);
    }

    fn warnings(host: &MockHost) -> Vec<String> {
        host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Warning).map(|n| n.body).collect()
    }

    const HINT: &str = "Use the Stop button in the Run tool window.";

    #[test]
    fn stop_not_found_or_invalid_detaches_with_a_warning() {
        for err in [Error::NotFound("no active run plugin-op-1".into()), Error::Invalid("invalid run id".into())] {
            let (host, project) = setup();
            start(&project, "a").unwrap();
            crate::util::calls::fail_next_stop(err);
            stop(&project, "a").unwrap();
            let rec = RunState::load(ROOT).get("a").cloned().unwrap();
            assert_eq!(rec.phase, RunPhase::Detached);
            assert!(!rec.op_id.is_empty());
            let w = warnings(&host);
            assert_eq!(w.len(), 1);
            assert!(w[0].starts_with("Couldn't stop \"a\": OpenIDEA no longer links this run to the plugin (the plugin was reloaded)."), "{w:?}");
            assert!(w[0].ends_with(HINT), "{w:?}");
        }
    }

    #[test]
    fn stop_of_a_lost_terminal_session_detaches() {
        let (host, project) = setup();
        run_in_terminal(&project, "a").unwrap();
        host.finish_terminal("rcm:rcm-a");
        stop(&project, "a").unwrap();
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
        assert_eq!(warnings(&host).len(), 1);
    }

    /// A fresh-heartbeat activation of a new plugin instance (the host reloaded the plugin).
    fn reload(host: &MockHost) {
        state::new_instance_for_test();
        let _ = openidea_plugin::host::storage::set("heartbeat-ms", &now_ms().to_string());
        host.context("bigbasti.run-config-manager");
        on_activate();
    }

    #[test]
    fn reload_detaches_runs_of_the_previous_instance() {
        let (host, project) = setup();
        state::set_now_for_test(1_000_000_000);
        start(&project, "a").unwrap();
        run_in_terminal(&project, "b").unwrap();
        let mut st = RunState::load(ROOT);
        st.upsert(RunRecord::new("q", "rcm-q", RunPhase::Queued));
        st.upsert(RunRecord::new("p", "rcm-p", RunPhase::Preparing));
        let mut gone = RunRecord::new("f", "rcm-f", RunPhase::Failed);
        gone.op_id = "op-f".into();
        gone.exit_status = Some(1);
        st.upsert(gone);
        st.save();
        // Activation of the same instance (an idle reclaim keeps the host's operations) changes nothing.
        let before = RunState::load(ROOT);
        on_activate();
        assert_eq!(RunState::load(ROOT), before);
        reload(&host);
        let st = RunState::load(ROOT);
        let phase = |id: &str| st.get(id).unwrap().phase;
        assert_eq!(phase("a"), RunPhase::Detached);
        assert_eq!(phase("b"), RunPhase::Detached, "terminal operations are cleared too");
        assert_eq!(phase("q"), RunPhase::Queued);
        assert_eq!(phase("p"), RunPhase::Preparing);
        assert_eq!(phase("f"), RunPhase::Failed);
        assert!(host.timers().contains_key("heartbeat"));
        // A new run records the current instance and survives the next activation of it.
        let mut st = RunState::load(ROOT);
        st.remove("a");
        st.save();
        start(&project, "a").unwrap();
        on_activate();
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Starting);
    }

    #[test]
    fn exit_events_clear_a_detached_record_by_config_id() {
        let (host, project) = setup();
        start(&project, "a").unwrap();
        run_in_terminal(&project, "b").unwrap();
        reload(&host);
        on_event(&exited("run-7", "rcm-a", 0, true));
        assert!(RunState::load(ROOT).get("a").is_none());
        on_event(&ev("terminal-exited", json!({"id":"term-9","key":"rcm:rcm-b","status":0,"closed":true})));
        assert!(RunState::load(ROOT).records.is_empty());
    }

    #[test]
    fn stopping_without_an_exit_restores_the_phase_after_15s() {
        let (host, project) = setup();
        state::set_now_for_test(1_000_000);
        let op = start(&project, "a").unwrap();
        restart(&project, "a").unwrap();
        let timer = STOP_TIMER.to_string();
        assert_eq!(host.timers().get(&timer), Some(&15_000));
        state::set_now_for_test(1_015_000);
        on_event(&host.fire_timer(&timer).unwrap());
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.restart_pending), (RunPhase::Starting, false), "the phase it had before Stop");
        let w = warnings(&host);
        assert_eq!(w.len(), 1);
        assert!(w[0].starts_with("Couldn't stop \"a\"") && w[0].ends_with(HINT), "{w:?}");
        // An exit in time cancels the timer.
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().phase = RunPhase::Running;
        st.save();
        stop(&project, "a").unwrap();
        assert!(host.timers().contains_key(&timer));
        on_event(&exited(&op, "rcm-a", 0, true));
        assert!(!host.timers().contains_key(&timer), "timer cancelled on exit");
        assert!(RunState::load(ROOT).records.is_empty());
        assert_eq!(warnings(&host).len(), 1);
        // Terminal exits cancel it too.
        run_in_terminal(&project, "a").unwrap();
        stop(&project, "a").unwrap();
        assert!(host.timers().contains_key(&timer));
        let op = RunState::load(ROOT).get("a").unwrap().op_id.clone();
        on_event(&ev("terminal-exited", json!({"id":op,"key":"rcm:rcm-a","status":130,"closed":false})));
        assert!(!host.timers().contains_key(&timer));
    }

    /// After a crash restart the host still has the run (no `clear_plugin`): Stop reaches it.
    #[test]
    fn stop_of_a_detached_run_tries_the_host_first() {
        let (host, project) = setup();
        state::set_now_for_test(1_000_000);
        let op = start(&project, "a").unwrap();
        reload(&host);
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
        stop(&project, "a").unwrap();
        assert_eq!(host.stopped_runs(), vec![op.clone()]);
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Stopping);
        // No exit: back to Detached, not to a phase it never had.
        state::set_now_for_test(1_020_000);
        on_event(&host.fire_timer(STOP_TIMER).unwrap());
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
        stop(&project, "a").unwrap();
        on_event(&exited(&op, "rcm-a", 143, true));
        assert!(RunState::load(ROOT).records.is_empty());
    }

    #[test]
    fn restart_of_a_detached_run_stops_it_first() {
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        reload(&host);
        restart(&project, "a").unwrap();
        assert_eq!(host.stopped_runs(), vec![op.clone()]);
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.restart_pending), (RunPhase::Stopping, true));
        on_event(&exited(&op, "rcm-a", 143, true));
        assert_eq!(host.configuration_runs().len(), 2, "started again after the exit");
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Starting);
    }

    #[test]
    fn restart_of_a_lost_detached_run_keeps_it_with_the_hint() {
        let (host, project) = setup();
        start(&project, "a").unwrap();
        reload(&host);
        crate::util::calls::fail_next_stop(Error::NotFound("no active run".into()));
        restart(&project, "a").unwrap();
        assert_eq!(host.configuration_runs().len(), 1, "no duplicate start");
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.restart_pending), (RunPhase::Detached, false));
        let w = warnings(&host);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("\"a\"") && w[0].ends_with(HINT), "{w:?}");
    }

    #[test]
    fn forget_removes_only_a_detached_record() {
        let (host, project) = setup();
        start(&project, "a").unwrap();
        start(&project, "b").unwrap();
        reload(&host);
        let mut st = RunState::load(ROOT);
        st.get_mut("b").unwrap().phase = RunPhase::Running;
        st.save();
        forget(&project, "a").unwrap();
        forget(&project, "b").unwrap();
        assert!(RunState::load(ROOT).get("a").is_none());
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Running);
        assert!(host.stopped_runs().is_empty());
    }

    #[test]
    fn start_of_a_detached_run_is_refused_with_a_hint() {
        let (host, project) = setup();
        start(&project, "a").unwrap();
        reload(&host);
        let e = start(&project, "a").unwrap_err();
        assert!(e.contains("still tracked as running") && e.contains("Stop it first or Forget it"), "{e}");
        let e = run_in_terminal(&project, "a").unwrap_err();
        assert!(e.contains("Stop it first or Forget it"), "{e}");
        assert_eq!(host.configuration_runs().len(), 1);
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
    }

    #[test]
    fn events_of_its_own_operation_heal_a_detached_run() {
        let (host, project) = setup();
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        let op = start(&project, "a").unwrap();
        let op_b = start(&project, "b").unwrap();
        reload(&host);
        // Another run of the same configuration does not heal it.
        on_event(&ev("run-started", json!({"id":"other","config":"rcm-a","debug":false})));
        assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
        on_event(&ev("run-started", json!({"id":op,"config":"rcm-a","debug":false})));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.instance_id), (RunPhase::Running, state::instance_id()));
        on_event(&output(&op_b, "rcm-b", "noise\n"));
        let rec = RunState::load(ROOT).get("b").cloned().unwrap();
        assert_eq!((rec.phase, rec.instance_id), (RunPhase::Running, state::instance_id()));
    }

    #[test]
    fn malformed_events_are_ignored() {
        let (_h, project) = setup();
        start(&project, "a").unwrap();
        on_event(&Event::Other { kind: "run-exited".into(), data: "not json".into() });
        on_event(&Event::Other { kind: "run-started".into(), data: "{".into() });
        on_event(&ev("run-exited", json!({"id": 5})));
        assert_eq!(RunState::load(ROOT).records.len(), 1);
    }

    #[test]
    fn stale_records_dropped_after_restart() {
        for (age, survives) in [(200_000u64, false), (30_000, true)] {
            let (host, _project) = setup();
            state::set_now_for_test(1_000_000_000);
            let mut st = RunState::load(ROOT);
            let mut rec = RunRecord::new("a", "rcm-a", RunPhase::Running);
            rec.op_id = "op".into();
            st.upsert(rec);
            st.save();
            host.context("bigbasti.run-config-manager");
            let _ = openidea_plugin::host::storage::set("heartbeat-ms", &(1_000_000_000u64 - age).to_string());
            on_activate();
            assert_eq!(!RunState::load(ROOT).records.is_empty(), survives, "age {age}");
            assert_eq!(host.timers().contains_key("heartbeat"), survives);
        }
    }

    #[test]
    fn activation_drops_leftovers_of_an_interrupted_start() {
        let (_host, _project) = setup();
        let now = 1_000_000_000u64;
        let rec = |id: &str, age: u64, op: &str| {
            let mut r = RunRecord::new(id, &format!("rcm-{id}"), RunPhase::Preparing);
            r.started_ms = now - age;
            r.op_id = op.into();
            r
        };
        let mut st = RunState::load(ROOT);
        st.upsert(rec("a", 31_000, ""));
        st.upsert(rec("b", 10_000, ""));
        st.upsert(rec("c", 31_000, "op-c"));
        st.save();
        state::set_now_for_test(now);
        let _ = openidea_plugin::host::storage::set("heartbeat-ms", &now.to_string());
        on_activate();
        let left: Vec<String> = RunState::load(ROOT).records.into_iter().map(|r| r.config_id).collect();
        assert_eq!(left, ["b", "c"]);
    }

    #[test]
    fn heartbeat_rearmed_while_running() {
        let (host, project) = setup();
        state::set_now_for_test(5_000);
        let op = start(&project, "a").unwrap();
        assert_eq!(host.timers().get("heartbeat"), Some(&60_000));
        assert_eq!(host.storage().get("heartbeat-ms").map(String::as_str), Some("5000"));
        state::set_now_for_test(65_000);
        let e = host.fire_timer("heartbeat").unwrap();
        on_event(&e);
        assert_eq!(host.storage().get("heartbeat-ms").map(String::as_str), Some("65000"));
        assert!(host.timers().contains_key("heartbeat"));
        // No records left: the timer is not re-armed.
        on_event(&exited(&op, "rcm-a", 0, false));
        let e = host.fire_timer("heartbeat").unwrap();
        on_event(&e);
        assert!(!host.timers().contains_key("heartbeat"));
    }

    #[test]
    fn stale_sweep_clears_records_of_unlisted_projects() {
        let (host, _p) = setup();
        state::set_now_for_test(1_000_000_000);
        let mut st = RunState::empty("/closed/project");
        st.upsert(RunRecord::new("x", "rcm-x", RunPhase::Running));
        st.save();
        let _ = openidea_plugin::host::storage::set("heartbeat-ms", "1");
        on_activate();
        assert!(RunState::load("/closed/project").records.is_empty());
        assert!(host.storage().keys().all(|k| !k.starts_with("runs/")));
    }

    #[test]
    fn missing_heartbeat_counts_as_stale() {
        let (host, _p) = setup();
        let mut st = RunState::load(ROOT);
        st.upsert(RunRecord::new("a", "rcm-a", RunPhase::Running));
        st.save();
        assert!(host.storage().get("heartbeat-ms").is_none());
        on_activate();
        assert!(RunState::load(ROOT).records.is_empty());
    }

    #[test]
    fn watch_op_events_do_not_touch_the_main_run() {
        let (_h, project) = setup();
        let op = start(&project, "a").unwrap();
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().watch_op_id = Some("w1".into());
        st.get_mut("a").unwrap().restart_pending = true;
        st.save();
        on_event(&ev("run-started", json!({"id":"w1","config":"rcm-a.watch","debug":false})));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.run_id, rec.phase), (None, RunPhase::Starting));
        on_event(&exited("w1", "rcm-a.watch", 1, false));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.op_id.as_str(), rec.phase, rec.watch_op_id), (op.as_str(), RunPhase::Starting, None));
        assert_eq!(_h.configuration_runs().len(), 1);
    }

    fn output(run: &str, cfg: &str, text: &str) -> Event {
        ev("run-output", json!({"runId":run,"configId":cfg,"stream":"stdout","text":text}))
    }

    /// A record of kind `npm` that the host reported started, as if launched with `run.output`.
    fn tracked(phase: RunPhase) -> (MockHost, Project) {
        let (host, project) = setup();
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        let mut st = RunState::load(ROOT);
        let mut rec = RunRecord::new("a", "rcm-a", phase);
        rec.op_id = "op1".into();
        rec.kind = "npm".into();
        st.upsert(rec);
        st.save();
        (host, project)
    }

    fn phase() -> RunPhase {
        RunState::load(ROOT).get("a").unwrap().phase
    }

    #[test]
    fn ready_output_marks_running_by_config_or_run_id() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&output("run-9", "rcm-a", "compiling\n"));
        assert_eq!(phase(), RunPhase::Starting);
        on_event(&output("run-9", "plugin:x:rcm-a", "ready in 300 ms\n"));
        assert_eq!(phase(), RunPhase::Running);
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().phase = RunPhase::Starting;
        st.save();
        on_event(&output("op1", "other", "ready in 3 ms"));
        assert_eq!(phase(), RunPhase::Running);
    }

    fn http_run() {
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().kind = "http-request".into();
        st.save();
    }

    #[test]
    fn http_status_line_is_ready_and_an_error_answer_fails_the_run_after_exit_0() {
        let (_h, _p) = tracked(RunPhase::Starting);
        http_run();
        // The status line may arrive split across chunks; a redirect's earlier answer is superseded.
        on_event(&output("op1", "rcm-a", "HTTP/1.1 301 Moved\r\nLocation: /x\r\n\r\nHTTP/2 4"));
        assert_eq!((phase(), RunState::load(ROOT).get("a").unwrap().http_status), (RunPhase::Running, Some(301)));
        on_event(&output("op1", "rcm-a", "04 \r\ncontent-type: text/plain\r\n\r\n{\"note\": \"HTTP/1.1 500 inside a line\"}"));
        assert_eq!(RunState::load(ROOT).get("a").unwrap().http_status, Some(404));
        on_event(&exited("op1", "rcm-a", 0, false));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.exit_status, rec.http_status), (RunPhase::Failed, Some(22), Some(404)));
    }

    #[test]
    fn a_body_that_looks_like_a_status_line_never_overrides_the_answer() {
        let (_h, _p) = tracked(RunPhase::Starting);
        http_run();
        let rec = || RunState::load(ROOT).get("a").cloned().unwrap();
        // Same chunk, then a later chunk (the scan stopped at the end of the headers).
        on_event(&output("op1", "rcm-a", "HTTP/1.1 200 OK\r\nA: b\r\n\r\nHTTP/1.1 404 Not Found\r\n"));
        assert_eq!((rec().http_status, rec().http_status_final), (Some(200), true));
        on_event(&output("op1", "rcm-a", "x\nHTTP/1.1 500 Oops\r\n\r\n"));
        assert_eq!((rec().http_status, rec().tail.as_str()), (Some(200), ""), "no scanning after the final answer");
        on_event(&exited("op1", "rcm-a", 0, false));
        assert!(RunState::load(ROOT).records.is_empty());
        // 1xx and redirect hops are not final.
        let (_h, _p) = tracked(RunPhase::Starting);
        http_run();
        on_event(&output("op1", "rcm-a", "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 302 Found\r\nLocation: /\r\n\r\n"));
        assert_eq!((rec().http_status, rec().http_status_final), (Some(302), false));
        on_event(&output("op1", "rcm-a", "HTTP/1.1 200 OK\r\n\r\nbody"));
        assert_eq!((rec().http_status, rec().http_status_final), (Some(200), true));
    }

    #[test]
    fn http_success_or_unknown_status_leaves_nothing_after_exit_0() {
        let (_h, _p) = tracked(RunPhase::Starting);
        http_run();
        on_event(&output("op1", "rcm-a", "HTTP/1.1 204 No Content\r\n\r\n"));
        on_event(&exited("op1", "rcm-a", 0, false));
        assert!(RunState::load(ROOT).records.is_empty());
        // Without run.output there is no status: only the exit status counts.
        let (_h, _p) = tracked(RunPhase::Starting);
        http_run();
        on_event(&exited("op1", "rcm-a", 0, false));
        assert!(RunState::load(ROOT).records.is_empty());
        let (_h, _p) = tracked(RunPhase::Starting);
        http_run();
        on_event(&exited("op1", "rcm-a", 7, false));
        assert_eq!(RunState::load(ROOT).get("a").unwrap().exit_status, Some(7));
    }

    #[test]
    fn failure_output_marks_failed_and_beats_ready() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&output("run-9", "rcm-a", "npm ERR! boom\nready in 3 ms\n"));
        assert_eq!(phase(), RunPhase::Failed);
    }

    #[test]
    fn rebuild_cycle() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&output("r", "rcm-a", "Compiling...\n"));
        assert_eq!(phase(), RunPhase::Starting, "no rebuild before the first ready");
        on_event(&output("r", "rcm-a", "Compiled successfully\n"));
        assert_eq!(phase(), RunPhase::Running);
        on_event(&output("r", "rcm-a", "[vite] page reload x\n"));
        assert_eq!(phase(), RunPhase::Rebuilding);
        on_event(&output("r", "rcm-a", "Compiled successfully\n"));
        assert_eq!(phase(), RunPhase::Running);
    }

    #[test]
    fn ready_match_split_across_chunks() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&output("r", "rcm-a", "noise\nVITE v5  rea"));
        assert_eq!(phase(), RunPhase::Starting);
        assert_eq!(carried_tail(ROOT, "a"), "VITE v5  rea");
        on_event(&output("r", "rcm-a", "dy in 324 ms\n"));
        assert_eq!(phase(), RunPhase::Running);
        assert_eq!(carried_tail(ROOT, "a"), "");
        assert_eq!(RunState::load(ROOT).get("a").unwrap().tail, "", "persisted with the phase change");
    }

    #[test]
    fn tail_is_capped_and_char_safe() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&output("r", "rcm-a", &"é".repeat(5000)));
        let tail = carried_tail(ROOT, "a");
        assert!(tail.len() <= state::TAIL_MAX && tail.len() > state::TAIL_MAX - 4);
        assert!(tail.chars().all(|c| c == 'é'));
    }

    /// M1: host op ids come from a counter of the host process; after a quick IDE restart a new
    /// run can get the op id an older record still holds. The new run owns it.
    #[test]
    fn a_reissued_op_id_never_binds_to_an_older_record() {
        let (host, project) = setup();
        let mut st = RunState::load(ROOT);
        let mut old = RunRecord::new("b", "rcm-b", RunPhase::Detached);
        old.op_id = "mock-run-0".into();
        old.instance_id = "earlier".into();
        st.upsert(old);
        st.save();
        let op = start(&project, "a").unwrap();
        assert_eq!(op, "mock-run-0", "the mock reissues the old id");
        let b = RunState::load(ROOT).get("b").cloned().unwrap();
        assert_ne!(b.op_id, op);
        assert_eq!(b.phase, RunPhase::Detached);
        on_event(&exited(&op, "rcm-a", 0, false));
        assert!(RunState::load(ROOT).get("a").is_none(), "the exit is a's");
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Detached, "b untouched");
        // Stop on b still goes the detached way (the host does not know its old id).
        stop(&project, "b").unwrap();
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Detached);
        assert!(host.stopped_runs().is_empty());
    }

    /// M1: a launch whose op id is not above every id seen before means the host process was
    /// restarted (its counter started over): op ids of earlier instances are void.
    #[test]
    fn a_host_restart_voids_op_ids_of_earlier_instances() {
        let (_host, project) = setup();
        let _ = host::storage::set("op-seq", "50");
        let mut st = RunState::load(ROOT);
        let mut old = RunRecord::new("b", "rcm-b", RunPhase::Detached);
        old.op_id = "mock-run-7".into();
        old.instance_id = "earlier".into();
        st.upsert(old);
        st.save();
        start(&project, "a").unwrap();
        // Another configuration's run (started from the IDE) gets op 7 of the new host process.
        on_event(&ev("run-started", json!({"id":"mock-run-7","config":"rcm-x","debug":false})));
        assert_eq!(RunState::load(ROOT).get("b").unwrap().phase, RunPhase::Detached, "not healed by a reissued id");
        // Without a restart (ids above every id seen) nothing is voided.
        let (_host, project) = setup();
        let mut st = RunState::load(ROOT);
        let mut old = RunRecord::new("b", "rcm-b", RunPhase::Detached);
        old.op_id = "mock-run-7".into();
        old.instance_id = "earlier".into();
        st.upsert(old);
        st.save();
        start(&project, "a").unwrap();
        assert_eq!(RunState::load(ROOT).get("b").unwrap().op_id, "mock-run-7");
    }

    /// I3: a chatty run costs one state read per chunk; the carried tail is persisted only every
    /// `TAIL_PERSIST_EVERY` chunks (or with a phase change), and chains are not polled.
    #[test]
    fn output_hot_path_does_not_write_storage_per_chunk() {
        let (_h, _p) = tracked(RunPhase::Running);
        crate::util::calls::reset();
        for i in 0..50 {
            on_event(&output("op1", "rcm-a", &format!("line {i}\npartial {i}")));
        }
        assert!(crate::util::calls::count("state_save") <= 50 / TAIL_PERSIST_EVERY, "saves: {}", crate::util::calls::count("state_save"));
        assert!(crate::util::calls::count("state_load") <= 50, "loads: {}", crate::util::calls::count("state_load"));
        assert_eq!(crate::util::calls::count("orch_poll"), 0, "no chain, no phase change: no poll");
        assert_eq!(phase(), RunPhase::Running);
        // The split-chunk match still works with the in-memory tail.
        on_event(&output("op1", "rcm-a", "\n[vite] page rel"));
        on_event(&output("op1", "rcm-a", "oad x\n"));
        assert_eq!(phase(), RunPhase::Rebuilding);
    }

    #[test]
    fn output_of_a_kind_without_patterns_is_not_scanned_or_saved() {
        let (_h, _p) = tracked(RunPhase::Starting);
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().kind = "custom-command".into();
        st.save();
        crate::util::calls::reset();
        for i in 0..10 {
            on_event(&output("op1", "rcm-a", &format!("partial {i}")));
        }
        assert_eq!(crate::util::calls::count("state_save"), 0);
        assert_eq!(phase(), RunPhase::Starting);
    }

    /// I4: output flushed after (or in the same batch as) the exit never revives an exited run.
    #[test]
    fn late_output_of_an_exited_run_is_ignored() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&exited("op1", "rcm-a", 3, false));
        on_event(&output("op1", "rcm-a", "ready in 3 ms\n[vite] page reload x\n"));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!((rec.phase, rec.exit_status), (RunPhase::Failed, Some(3)));
        assert!(!rec.is_live(), "no phantom live row");
        // Queued placeholders ignore output too.
        let (_h, _p) = tracked(RunPhase::Queued);
        on_event(&output("op1", "rcm-a", "ready in 3 ms\n"));
        assert_eq!(phase(), RunPhase::Queued);
    }

    #[test]
    fn output_of_unknown_or_watch_runs_is_ignored() {
        let (_h, _p) = tracked(RunPhase::Starting);
        on_event(&output("zz", "rcm-a.watch", "ready in 3 ms\n"));
        on_event(&output("zz", "rcm-b", "ready in 3 ms\n"));
        on_event(&Event::Other { kind: "run-output".into(), data: "{".into() });
        assert_eq!(phase(), RunPhase::Starting);
    }

    #[test]
    fn without_run_output_capability_running_on_start() {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
        host.set_project_root(Some(ROOT));
        caps::set(&["process:sh".to_string()]);
        let text = json!({"version":"1.1.0","configurations":[{"id":"a","name":"a","type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false}}]}).to_string();
        host.add_file(".vscode/run.json", &text);
        let project = host.invocation().project().expect("project");
        host.set_execution_configurations(execution_list(&project));
        let op = start(&project, "a").unwrap();
        on_activate();
        assert!(!host.subscriptions().contains(&EventKind::RunOutput));
        on_event(&ev("run-started", json!({"id":op,"config":"rcm-a","debug":false})));
        assert_eq!(phase(), RunPhase::Running);
    }

    #[test]
    fn run_output_subscribed_only_with_capability() {
        let host = MockHost::install().with_capabilities(&["process:sh", "events", "storage", "run.output"]);
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        on_activate();
        assert!(host.subscriptions().contains(&EventKind::RunOutput));
    }

    struct Watching;
    impl adapters::Adapter for Watching {
        fn kind(&self) -> &'static str {
            "custom-command"
        }
        fn label(&self) -> &'static str {
            "t"
        }
        fn detect(&self, _p: &Project, _f: &str) -> adapters::Detection {
            unreachable!()
        }
        fn launch(&self, _c: &RunConfig, _x: &LaunchCtx) -> Result<crate::launch::LaunchSpec, String> {
            Ok(spec("main"))
        }
        fn watch_launch(&self, _c: &RunConfig, _x: &LaunchCtx) -> Option<crate::launch::LaunchSpec> {
            Some(spec("watch"))
        }
    }

    fn spec(prog: &str) -> crate::launch::LaunchSpec {
        use crate::util::shell::Word;
        crate::launch::LaunchSpec {
            cwd: Word::lit("/p"),
            env: vec![],
            path_prepend: vec![],
            program: Word::lit(prog),
            args: vec![],
            files: vec![],
            on_exit: None,
        }
    }

    fn spring_setup(answer: &'static str, status: i32) -> (MockHost, Project) {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
        host.set_project_root(Some(ROOT));
        caps::set(&["process:sh".to_string()]);
        platform::set_for_test(platform::Platform::Mac);
        host.on_process("sh", move |_, _| Ok(openidea_plugin::ProcessOutput { status: Some(status), stdout: answer.into(), stderr: "boom".into() }));
        let sb = json!({"id":"s","name":"api","type":"spring-boot","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"launchMode":"java-main","buildTool":"maven","gradleCommand":"./gradlew","profiles":"","mainClass":"com.x.App",
            "classpath":"stale.jar","jdkPath":"","module":"","gradlePath":"","mavenPath":"","buildRoot":"","recomputeClasspathOnRun":true}});
        host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":[sb]}).to_string());
        host.add_file("api/pom.xml", "<project/>");
        let project = host.invocation().project().expect("project");
        host.set_execution_configurations(execution_list(&project));
        (host, project)
    }

    fn written_script(ide_id: &str) -> String {
        let path = crate::launch::scripts::script_path(ROOT, ide_id, platform::Platform::Mac).unwrap();
        host::fs::read_file(&path).unwrap()
    }

    #[test]
    fn start_recomputes_the_classpath_before_writing_the_script() {
        let (host, project) = spring_setup("/m2/a.jar\n", 0);
        start(&project, "s").unwrap();
        let script = written_script("rcm-s");
        assert!(script.contains("'-cp' '/p/api/target/classes:/m2/a.jar' 'com.x.App'"), "{script}");
        assert!(host.tasks().iter().any(|t| t.title.contains("classpath") && t.ended));
        // The stored configuration keeps its classpath.
        assert!(project.read_file(".vscode/run.json").unwrap().contains("stale.jar"));
    }

    #[test]
    fn failed_recompute_launches_the_stored_classpath_and_tells_the_user() {
        let (host, project) = spring_setup("", 1);
        start(&project, "s").unwrap();
        assert!(written_script("rcm-s").contains("'-cp' 'stale.jar'"));
        let n = host.notifications();
        assert!(n.iter().any(|n| n.level == openidea_plugin::NotificationLevel::Warning && n.body.contains("api") && n.body.contains("boom")), "{:?}", n.iter().map(|n| &n.body).collect::<Vec<_>>());
        assert_eq!(host.configuration_runs()[0].1, "rcm-s");
    }

    #[test]
    fn hanging_recompute_is_killed_and_the_stored_classpath_runs() {
        let (host, project) = spring_setup("", 0);
        state::set_now_for_test(1_000_000);
        let killed = crate::proc::test::hanging(1_000, "");
        start(&project, "s").unwrap();
        assert!(killed.get());
        assert!(written_script("rcm-s").contains("'-cp' 'stale.jar'"));
        assert!(host.notifications().iter().any(|n| n.level == openidea_plugin::NotificationLevel::Warning && n.body.contains("did not finish within 90s")));
        assert_eq!(host.configuration_runs()[0].1, "rcm-s");
    }

    #[test]
    fn watch_side_run_started_and_stopped() {
        static W: Watching = Watching;
        adapters::register_for_test(&W);
        let (host, project) = setup();
        let op = start(&project, "a").unwrap();
        let runs = host.configuration_runs();
        assert_eq!(runs.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["rcm-a", "rcm-a.watch"]);
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert_eq!(rec.watch_op_id.as_deref(), Some(runs[1].0.as_str()));
        stop(&project, "a").unwrap();
        assert_eq!(host.stopped_runs(), vec![runs[1].0.clone(), op.clone()]);
        on_event(&exited(&op, "rcm-a", 0, true));
        assert!(RunState::load(ROOT).records.is_empty());
        // The exit of the main run also stops a watch that is still alive.
        let op2 = start(&project, "a").unwrap();
        let w2 = RunState::load(ROOT).get("a").unwrap().watch_op_id.clone().unwrap();
        on_event(&exited(&op2, "rcm-a", 0, false));
        assert!(host.stopped_runs().contains(&w2));
    }
}
