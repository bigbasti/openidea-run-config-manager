//! Dependency chains and group runs (port of `src/services/DependencyOrchestrator.ts` and the
//! group runs of `GroupService.ts`).
//!
//! A chain is an ordered list of steps. Each step is started, awaited until its run counts as
//! started, then (when the dependency edge has a delay) held for `delay` seconds on a timer, and
//! the next step is started. The chain lives in storage (`orch/<fnv(root)>`) so it survives idle
//! reclaim of the plugin; every run event and timer re-examines it. Steps and final configurations
//! not yet started show as `Queued` records; an abort turns them into `Skipped`.
//!
//! Readiness, as in the TS orchestrator (`exec.isStarted(id) || exec.isRunning(id)`): a dependency
//! is ready as soon as its process has started (the host's run-started event) or is `Running` or
//! `Rebuilding`. It does NOT wait for ready patterns, so dependencies that never signal readiness
//! (java, custom commands) do not hang the chain. It gives up after [`RUNNING_TIMEOUT_MS`].
//!
//! Timers: every chain stores the deadline of its current stage (start timeout or delay), and ONE
//! plugin-wide timer ([`CHAIN_TIMER`]) is armed for the earliest deadline of all chains. The host
//! drops a plugin's timers when it reloads it, so activation re-arms it ([`rearm`]); a chain whose
//! deadline passed meanwhile advances (delay) or times out as soon as it fires. A chain whose
//! timer was lost anyway counts as stale once its deadline is [`STALE_GRACE_MS`] overdue: Run on
//! its root starts it afresh, and Stop on the root (or Stop All) cancels it.

use openidea_plugin::{host, NotificationLevel, Project};
use serde::{Deserialize, Serialize};

use super::controller::{self, Watch};
use super::state::{now_ms, RunPhase, RunRecord, RunState};
use crate::launch::ids;
use crate::model::RunConfig;
use crate::store::{ConfigStore, Loaded};
use crate::util::hash::fnv1a64_hex;
use crate::view::tree::child_folders;

/// How long a dependency may take to start before the chain is abandoned (the TS `RUNNING_TIMEOUT_MS`).
pub const RUNNING_TIMEOUT_MS: u32 = 120_000;
/// The one timer of all chains (of all projects): it fires at the earliest stored deadline.
pub const CHAIN_TIMER: &str = "orch";
/// A chain whose deadline is overdue by this much lost its timer: it may be started again.
pub const STALE_GRACE_MS: u64 = 5_000;
/// Shown for `launch:` / `task:` dependency refs.
pub const UNSUPPORTED_REF: &str = "VS Code launch/task dependencies are not supported in OpenIDEA";

const TITLE: &str = "Run Configurations";

/// Outcome of planning the dependencies of a configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanResult {
    /// Dependency config ids in start order (depth first, root not included).
    Ok(Vec<String>),
    /// The offending path of `rcm:` refs, root first, the repeated ref last.
    Cycle(Vec<String>),
    /// A dependency that cannot be started, with the reason.
    Missing(String),
}

/// Dependencies of `root_id` in start order, each with the delay (seconds) of its first edge.
pub fn plan_steps(root_id: &str, configs: &[RunConfig]) -> Result<Vec<(String, u32)>, PlanResult> {
    struct Walk<'a> {
        configs: &'a [RunConfig],
        steps: Vec<(String, u32)>,
        visiting: Vec<String>,
        done: Vec<String>,
    }
    fn walk(w: &mut Walk, cfg: &RunConfig, trail: &mut Vec<String>) -> Result<(), PlanResult> {
        for dep in cfg.depends_on() {
            let r = dep.reference;
            if w.done.contains(&r) {
                continue;
            }
            if w.visiting.contains(&r) {
                let mut path = trail.clone();
                path.push(r);
                return Err(PlanResult::Cycle(path));
            }
            if r.starts_with("launch:") || r.starts_with("task:") {
                return Err(PlanResult::Missing(UNSUPPORTED_REF.to_string()));
            }
            let target = r.strip_prefix("rcm:").and_then(|id| w.configs.iter().find(|c| c.id() == id));
            let Some(target) = target else {
                return Err(PlanResult::Missing(format!("Dependency \"{r}\" not found — may have been renamed or removed.")));
            };
            w.visiting.push(r.clone());
            trail.push(r.clone());
            walk(w, target, trail)?;
            trail.pop();
            w.steps.push((target.id().to_string(), dep.delay_seconds));
            w.visiting.retain(|v| *v != r);
            w.done.push(r);
        }
        Ok(())
    }
    let Some(root) = configs.iter().find(|c| c.id() == root_id) else {
        return Err(PlanResult::Missing(format!("unknown configuration {root_id}")));
    };
    let root_ref = format!("rcm:{root_id}");
    let mut w = Walk { configs, steps: Vec::new(), visiting: vec![root_ref.clone()], done: Vec::new() };
    walk(&mut w, root, &mut vec![root_ref])?;
    Ok(w.steps)
}

/// Port of `DependencyOrchestrator.buildPlan` for `rcm:` refs.
pub fn plan(root_id: &str, configs: &[RunConfig]) -> PlanResult {
    match plan_steps(root_id, configs) {
        Ok(steps) => PlanResult::Ok(steps.into_iter().map(|(id, _)| id).collect()),
        Err(e) => e,
    }
}

// ---- persisted chain ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Step {
    id: String,
    delay: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Stage {
    /// `steps[cur]` is to be started.
    Start,
    /// `steps[cur]` was started; waiting for it to count as started.
    Waiting,
    /// `steps[cur]` is up; waiting out its delay timer.
    Delaying,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Orch {
    /// The root configuration's id (`grp:<path>` for a group run): one chain per id at a time.
    id: String,
    steps: Vec<Step>,
    cur: usize,
    stage: Stage,
    /// Started together once every step is up.
    finals: Vec<String>,
    /// Name of the root configuration (or of the group when `group`).
    subject: String,
    group: bool,
    /// Waiting: when the start times out; Delaying: when the delay is over (epoch ms). `None` in
    /// chains stored by an earlier version ([`rearm`] fills it in).
    #[serde(default)]
    deadline_ms: Option<u64>,
    /// The configurations of the chain started with Debug (the root, or a group's members).
    #[serde(default)]
    debug: Vec<String>,
    /// The configurations of the chain started with monitoring (the root).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    monitor: Vec<String>,
    /// The configurations of the chain started with the network monitor (the root).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    network: Vec<String>,
}

impl Orch {
    /// How `id` of this chain is watched when it starts.
    fn watch(&self, id: &str) -> Watch {
        if self.monitor.iter().any(|m| m == id) {
            Watch::Jmx
        } else if self.network.iter().any(|m| m == id) {
            Watch::Network
        } else {
            Watch::Off
        }
    }
}

fn prefix(root: &str) -> String {
    format!("orch/{}/", fnv1a64_hex(root))
}

fn key(root: &str, id: &str) -> String {
    format!("{}{}", prefix(root), fnv1a64_hex(id))
}

fn load(root: &str, id: &str) -> Option<Orch> {
    serde_json::from_str(&host::storage::get(&key(root, id)).ok().flatten()?).ok()
}

fn load_all(root: &str) -> Vec<Orch> {
    host::storage::keys(&prefix(root))
        .unwrap_or_default()
        .iter()
        .filter_map(|k| serde_json::from_str(&host::storage::get(k).ok().flatten()?).ok())
        .collect()
}

fn save(root: &str, o: &Orch) {
    if let Ok(t) = serde_json::to_string(o) {
        let _ = host::storage::set(&key(root, &o.id), &t);
    }
    arm();
}

/// Removes the chain (and re-arms the timer for the chains that are left).
fn clear(root: &str, o: &Orch) {
    let _ = host::storage::delete(&key(root, &o.id));
    arm();
}

/// Every stored chain of every project (also of projects that are not open now).
fn every_chain() -> Vec<(String, Orch)> {
    host::storage::keys("orch/")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|k| {
            let o = serde_json::from_str(&host::storage::get(&k).ok().flatten()?).ok()?;
            Some((k, o))
        })
        .collect()
}

/// Arms [`CHAIN_TIMER`] for the earliest deadline of the chains of the open projects, or cancels
/// it when none is left. (A closed project's chain cannot be driven: an overdue one would make
/// the timer fire again and again. It counts as stale when its root is run again.)
fn arm() {
    let open: Vec<String> = host::projects().unwrap_or_default().iter().filter_map(|p| p.root().ok()).map(|r| prefix(&r)).collect();
    let next = every_chain().into_iter().filter(|(k, _)| open.iter().any(|p| k.starts_with(p))).filter_map(|(_, o)| o.deadline_ms).min();
    match next {
        Some(at) => {
            let after = u32::try_from(at.saturating_sub(now_ms())).unwrap_or(u32::MAX).clamp(250, 86_400_000);
            if let Err(e) = host::schedule(CHAIN_TIMER, after) {
                host::log(openidea_plugin::LogLevel::Warn, &format!("orchestration timer: {e}"));
            }
        }
        None => host::cancel_schedule(CHAIN_TIMER),
    }
}

/// Activation: the host dropped the chain timer if it reloaded the plugin. Chains of an earlier
/// version get their deadline; the timer is armed for the earliest one (an overdue chain is
/// handled as soon as it fires).
pub fn rearm() {
    let now = now_ms();
    for (k, mut o) in every_chain() {
        if o.deadline_ms.is_none() {
            o.deadline_ms = Some(match o.stage {
                Stage::Delaying => now,
                _ => now + u64::from(RUNNING_TIMEOUT_MS),
            });
            if let Ok(t) = serde_json::to_string(&o) {
                let _ = host::storage::set(&k, &t);
            }
        }
    }
    arm();
}

/// The chain lost its timer (see the module docs).
fn stale(o: &Orch) -> bool {
    o.deadline_ms.is_none_or(|d| d.saturating_add(STALE_GRACE_MS) < now_ms())
}

/// Cancels the chain of root `id` (a configuration id, or `grp:<path>`): what it still had
/// queued is skipped. `true` when there was one.
pub fn cancel(root: &str, id: &str) -> bool {
    let Some(o) = load(root, id) else { return false };
    clear(root, &o);
    skip_pending(root, o.steps.iter().skip(o.cur).map(|s| s.id.clone()).chain(o.finals.iter().cloned()));
    true
}

/// Cancels every chain of the project (Stop All).
pub fn cancel_all(root: &str) {
    for o in load_all(root) {
        cancel(root, &o.id);
    }
}

fn configs_of(project: &Project) -> Result<Vec<RunConfig>, String> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => Ok(f.configs().0),
        Loaded::Missing => Err("no run.json".into()),
        Loaded::Broken { error, .. } => Err(error),
    }
}

fn name_of(configs: &[RunConfig], id: &str) -> String {
    configs.iter().find(|c| c.id() == id).map_or(id.to_string(), |c| c.name().to_string())
}

fn notify_error(body: &str) {
    host::notify(NotificationLevel::Error, TITLE, body);
}

fn plan_error(name: &str, e: PlanResult) -> String {
    match e {
        PlanResult::Cycle(path) => format!("Dependency cycle detected for \"{name}\": {}. No configs were started.", path.join(" → ")),
        PlanResult::Missing(m) => m,
        PlanResult::Ok(_) => String::new(),
    }
}

// ---- starting chains ----

/// Starts `config_id` after its dependencies: each one not already running is started and awaited
/// (plus its delay) in plan order. Without dependencies this is a plain start. `Ok("")`: the chain
/// is under way.
pub fn start_with_deps(project: &Project, config_id: &str) -> Result<String, String> {
    start_with_deps_as(project, config_id, false)
}

/// [`start_with_deps`]; with `debug` the configuration itself (not its dependencies) is debugged.
pub fn start_with_deps_as(project: &Project, config_id: &str, debug: bool) -> Result<String, String> {
    start_chain(project, config_id, debug, Watch::Off)
}

/// Run / Debug with Monitoring: [`start_with_deps_as`] with the configuration itself (not its
/// dependencies) monitored, as VS Code forwards `{ monitor: true }` to the root launch only.
pub fn start_with_deps_monitored(project: &Project, config_id: &str, debug: bool) -> Result<String, String> {
    start_chain(project, config_id, debug, Watch::Jmx)
}

/// Run / Debug with Network Monitor: [`start_with_deps_as`] with the network agent in the
/// configuration itself (not its dependencies), as VS Code forwards `{ networkMonitor: true }`.
pub fn start_with_deps_network(project: &Project, config_id: &str, debug: bool) -> Result<String, String> {
    start_chain(project, config_id, debug, Watch::Network)
}

fn start_chain(project: &Project, config_id: &str, debug: bool, watch: Watch) -> Result<String, String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let configs = configs_of(project)?;
    let steps = match plan_steps(config_id, &configs) {
        Ok(s) => s,
        Err(e) => return Err(plan_error(&name_of(&configs, config_id), e)),
    };
    if steps.is_empty() {
        return controller::start_with(project, config_id, debug, watch);
    }
    let st = RunState::load(&root);
    controller::refuse_busy(&st, config_id)?;
    // A dependency that is up already is not restarted and its delay does not apply. One that is
    // starting (maybe for another chain) is not restarted either, but still awaited.
    let steps: Vec<Step> = steps
        .into_iter()
        .filter(|(id, _)| !st.get(id).is_some_and(ready))
        .map(|(id, delay)| Step { id, delay })
        .collect();
    if steps.is_empty() {
        return controller::start_with(project, config_id, debug, watch);
    }
    let subject = name_of(&configs, config_id);
    let debugged = if debug { vec![config_id.to_string()] } else { Vec::new() };
    let only = |w: Watch| if watch == w { vec![config_id.to_string()] } else { Vec::new() };
    begin(project, &root, &configs, config_id, steps, vec![config_id.to_string()], subject, false, debugged, (only(Watch::Jmx), only(Watch::Network)))?;
    Ok(String::new())
}

#[allow(clippy::too_many_arguments)]
fn begin(project: &Project, root: &str, configs: &[RunConfig], id: &str, steps: Vec<Step>, finals: Vec<String>, subject: String, group: bool, debug: Vec<String>, (monitor, network): (Vec<String>, Vec<String>)) -> Result<(), String> {
    if let Some(o) = load(root, id) {
        if !stale(&o) {
            return Err("Its dependency chain is already starting. Stop it or wait for it to finish.".into());
        }
        // Its timer was lost (a reload the activation could not recover from): start afresh.
        host::log(openidea_plugin::LogLevel::Info, &format!("dependency chain of {id} was stuck; starting it again"));
        clear(root, &o);
    }
    let mut st = RunState::load(root);
    let ide = ids::ide_ids(configs);
    for id in steps.iter().map(|s| &s.id).chain(&finals) {
        if st.get(id).is_some_and(RunRecord::is_up) {
            continue;
        }
        let ide_id = ide.iter().find(|(c, _)| c == id).map(|(_, i)| i.clone()).unwrap_or_default();
        let mut rec = RunRecord::new(id, &ide_id, RunPhase::Queued);
        if let Some(c) = configs.iter().find(|c| c.id() == id) {
            rec.kind = c.kind().to_string();
        }
        st.upsert(rec);
    }
    st.save();
    let mut o = Orch { id: id.to_string(), steps, cur: 0, stage: Stage::Start, finals, subject, group, deadline_ms: None, debug, monitor, network };
    drive(project, root, &mut o);
    Ok(())
}

/// Ids of the configurations of folder `path` and its sub-folders in the order the tree shows them
/// (sub-folders first, then the folder's own members).
fn ordered_members(configs: &[RunConfig], groups: &[String], path: &str) -> Vec<String> {
    let mut out = Vec::new();
    for sub in child_folders(groups, path) {
        out.extend(ordered_members(configs, groups, &sub));
    }
    out.extend(configs.iter().filter(|c| c.group().map(str::trim) == Some(path)).map(|c| c.id().to_string()));
    out
}

fn members_of(project: &Project, path: &str) -> Result<(Vec<RunConfig>, Vec<String>), String> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => {
            let configs = f.configs().0;
            let ids = ordered_members(&configs, &f.groups(), path);
            Ok((configs, ids))
        }
        Loaded::Missing => Err("no run.json".into()),
        Loaded::Broken { error, .. } => Err(error),
    }
}

/// Runs a folder (and its sub-folders). Sequential: one chain in tree order (members' dependencies
/// first), each step awaited, no delays; the first failure skips the rest. Parallel: the members'
/// dependencies come up first (when there are any not running), then all members start together.
pub fn run_group(project: &Project, path: &str, sequential: bool) -> Result<(), String> {
    run_group_as(project, path, sequential, false)
}

/// [`run_group`]; with `debug` every member that has a debugger is debugged (the others, and the
/// members' dependencies, run).
pub fn run_group_as(project: &Project, path: &str, sequential: bool, debug: bool) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let (configs, members) = members_of(project, path)?;
    let st = RunState::load(&root);
    // A detached member is still up: not started a second time.
    let active = |id: &str| st.get(id).is_some_and(RunRecord::is_up);
    let mut errors = Vec::new();
    let mut chain: Vec<Step> = Vec::new();
    let mut finals: Vec<String> = Vec::new();
    for id in members.iter().filter(|id| !active(id)) {
        match plan_steps(id, &configs) {
            Ok(deps) => {
                for (dep, delay) in deps {
                    if !st.get(&dep).is_some_and(ready) && !chain.iter().any(|s| s.id == dep) {
                        // Sequential chains are without delays; parallel ones keep the edge delay.
                        chain.push(Step { id: dep, delay: if sequential { 0 } else { delay } });
                    }
                }
            }
            Err(e) => {
                errors.push(format!("{}: {}", name_of(&configs, id), plan_error(&name_of(&configs, id), e)));
                continue;
            }
        }
        if sequential {
            if !chain.iter().any(|s| s.id == *id) {
                chain.push(Step { id: id.clone(), delay: 0 });
            }
        } else {
            finals.push(id.clone());
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    if chain.is_empty() && finals.is_empty() {
        return Ok(());
    }
    let debugged: Vec<String> = if debug {
        let debuggable = |id: &String| configs.iter().find(|c| c.id() == id).is_some_and(|c| crate::adapters::adapter(c.kind()).and_then(|a| a.debugger(c)).is_some());
        members.iter().filter(|id| debuggable(id)).cloned().collect()
    } else {
        Vec::new()
    };
    if chain.is_empty() {
        // Nothing to wait for: start every member at once.
        let errors: Vec<String> = finals
            .iter()
            .filter_map(|id| controller::start_with(project, id, debugged.contains(id), Watch::Off).err().map(|e| format!("{}: {e}", name_of(&configs, id))))
            .collect();
        return if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) };
    }
    begin(project, &root, &configs, &format!("grp:{path}"), chain, finals, path.to_string(), true, debugged, (Vec::new(), Vec::new()))
}

/// Stops a folder's running members and cancels a chain that is still starting them.
pub fn stop_group(project: &Project, path: &str) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let (configs, members) = members_of(project, path)?;
    cancel(&root, &format!("grp:{path}"));
    let st = RunState::load(&root);
    let targets: Vec<(String, String)> = members
        .iter()
        .filter(|id| st.get(id).is_some_and(|r| r.is_up() || r.is_pending()))
        .map(|id| (id.clone(), name_of(&configs, id)))
        .collect();
    crate::view::commands::stop_each(&targets, |id| controller::stop(project, id))
}

// ---- driving ----

/// A `Detached` run (the plugin lost control after a reload) is up as far as dependants care.
#[cfg(test)]
pub(super) fn is_ready(rec: &RunRecord) -> bool {
    ready(rec)
}

fn ready(rec: &RunRecord) -> bool {
    match rec.phase {
        RunPhase::Running | RunPhase::Rebuilding | RunPhase::Detached => true,
        RunPhase::Starting => rec.run_id.is_some(),
        _ => false,
    }
}

fn skip_pending(root: &str, ids: impl Iterator<Item = String>) {
    let mut st = RunState::load(root);
    for id in ids {
        if let Some(r) = st.get_mut(&id).filter(|r| r.phase == RunPhase::Queued) {
            r.phase = RunPhase::Skipped;
        }
    }
    st.save();
}

/// Ends the chain: what is still queued is skipped and the failing step is named. A step the IDE
/// does not list gets the reload hint (with its terminal fallback) as the only notification.
fn abort(project: &Project, root: &str, o: &Orch, failed: &str, reason: &str) {
    clear(root, o);
    skip_pending(root, o.steps.iter().skip(o.cur + 1).map(|s| s.id.clone()).chain(o.finals.iter().cloned()));
    if let Some(c) = super::unlisted::parse(reason) {
        super::unlisted::notify(project, &[c]);
        return;
    }
    let name = configs_of(project).map_or(failed.to_string(), |c| name_of(&c, failed));
    notify_error(&if o.group {
        format!("Group \"{}\": \"{name}\" failed to start — remaining configs skipped. {reason}", o.subject)
    } else {
        format!("Dependency \"{name}\" failed: {reason}. \"{}\" was NOT started.", o.subject)
    });
}

fn exit_reason(rec: Option<&RunRecord>) -> String {
    match rec {
        Some(r) => match r.exit_status {
            Some(code) => format!("exited with code {code}"),
            None => "reported a startup failure".into(),
        },
        None => "exited before it was ready".into(),
    }
}

fn finish(project: &Project, root: &str, o: &Orch) {
    clear(root, o);
    let st = RunState::load(root);
    let configs = configs_of(project).unwrap_or_default();
    let errors: Vec<String> = o
        .finals
        .iter()
        // Only what is still queued: a final the user stopped meanwhile stays stopped.
        .filter(|id| st.get(id).is_some_and(RunRecord::is_pending))
        .filter_map(|id| controller::start_with(project, id, o.debug.contains(id), o.watch(id)).err().map(|e| format!("{}: {e}", name_of(&configs, id))))
        .collect();
    if !errors.is_empty() {
        crate::view::commands::report(project, &errors.join("\n"));
    }
}

/// Advances the chain as far as the current run states allow, saving it (or clearing it when over).
fn drive(project: &Project, root: &str, o: &mut Orch) {
    loop {
        match o.stage {
            Stage::Start => {
                let Some(step) = o.steps.get(o.cur).cloned() else {
                    finish(project, root, o);
                    return;
                };
                let st = RunState::load(root);
                match st.get(&step.id) {
                    // Dropped while queued: the user cancelled the chain.
                    None => {
                        clear(root, o);
                        skip_pending(root, o.steps.iter().skip(o.cur + 1).map(|s| s.id.clone()).chain(o.finals.iter().cloned()));
                        return;
                    }
                    // Became active in the meantime: not restarted, no delay.
                    // (Another chain may have started it: still awaited, but its delay is moot.)
                    Some(r) if r.is_up() => o.steps[o.cur].delay = 0,
                    Some(_) => {
                        if let Err(e) = controller::start_with(project, &step.id, o.debug.contains(&step.id), o.watch(&step.id)) {
                            abort(project, root, o, &step.id, &e);
                            return;
                        }
                    }
                }
                o.stage = Stage::Waiting;
                o.deadline_ms = Some(now_ms() + u64::from(RUNNING_TIMEOUT_MS));
            }
            Stage::Waiting => {
                let rec = RunState::load(root).get(&o.steps[o.cur].id).cloned();
                let id = o.steps[o.cur].id.clone();
                match rec {
                    Some(r) if ready(&r) => {
                        // The start timeout is over with this stage: only the delay (if any) is due.
                        let delay = o.steps[o.cur].delay;
                        if delay > 0 {
                            o.stage = Stage::Delaying;
                            o.deadline_ms = Some(now_ms() + u64::from(delay) * 1000);
                            continue;
                        }
                        o.cur += 1;
                        o.stage = Stage::Start;
                        o.deadline_ms = None;
                        continue;
                    }
                    Some(r) if r.phase == RunPhase::Failed => {
                        abort(project, root, o, &id, &exit_reason(Some(&r)));
                        return;
                    }
                    Some(_) if o.deadline_ms.is_some_and(|d| d <= now_ms()) => {
                        abort(project, root, o, &id, &format!("did not reach running state within {}s", RUNNING_TIMEOUT_MS / 1000));
                        return;
                    }
                    Some(_) => {}
                    None => {
                        abort(project, root, o, &id, &exit_reason(None));
                        return;
                    }
                }
                save(root, o);
                return;
            }
            Stage::Delaying => {
                // A one-shot dependency may have exited cleanly meanwhile; only a failure aborts.
                let id = o.steps[o.cur].id.clone();
                if let Some(r) = RunState::load(root).get(&id).filter(|r| r.phase == RunPhase::Failed) {
                    abort(project, root, o, &id, &exit_reason(Some(r)));
                    return;
                }
                if o.deadline_ms.is_none_or(|d| d <= now_ms()) {
                    o.cur += 1;
                    o.stage = Stage::Start;
                    o.deadline_ms = None;
                    continue;
                }
                save(root, o);
                return;
            }
        }
    }
}

/// Re-examines the chains of every project after a run event.
pub fn poll_all() {
    // One key listing tells whether any chain exists at all (the usual case: none).
    if host::storage::keys("orch/").map_or(true, |k| k.is_empty()) {
        return;
    }
    let Ok(projects) = host::projects() else { return };
    for p in projects {
        let Ok(root) = p.root() else { continue };
        #[cfg(test)]
        crate::util::calls::hit("orch_poll");
        for mut o in load_all(&root) {
            drive(&p, &root, &mut o);
        }
    }
}

/// [`CHAIN_TIMER`] fired: every chain whose deadline passed advances (delay over) or times out.
pub fn on_timer() {
    poll_all();
    arm();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caps;
    use crate::runs::state;
    use crate::launch::scripts::execution_list;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::Event;
    use serde_json::{json, Value};

    const ROOT: &str = "/p";

    fn cc(id: &str, deps: &[(&str, u32)], group: Option<&str>) -> Value {
        let mut v = json!({"id":id,"name":format!("Cfg {id}"),"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false}});
        if !deps.is_empty() {
            v["dependsOn"] = deps.iter().map(|(r, d)| json!({"ref":r,"delaySeconds":d})).collect();
        }
        if let Some(g) = group {
            v["group"] = json!(g);
        }
        v
    }

    fn setup(configs: Vec<Value>) -> (MockHost, Project) {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
        host.set_project_root(Some(ROOT));
        caps::set(&["process:sh".to_string()]);
        host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":configs}).to_string());
        let project = host.invocation().project().expect("project");
        host.set_execution_configurations(execution_list(&project));
        (host, project)
    }

    fn parsed(configs: &[Value]) -> Vec<RunConfig> {
        configs.iter().map(|v| RunConfig::from_value(v.clone()).unwrap()).collect()
    }

    fn ev(kind: &str, data: Value) -> Event {
        Event::Other { kind: kind.into(), data: data.to_string() }
    }

    fn started(id: &str) {
        let op = RunState::load(ROOT).get(id).unwrap().op_id.clone();
        controller::on_event(&ev("run-started", json!({"id":op,"config":format!("rcm-{id}"),"debug":false})));
    }

    fn exited(id: &str, status: i32) {
        let op = RunState::load(ROOT).get(id).unwrap().op_id.clone();
        controller::on_event(&ev("run-exited", json!({"id":op,"config":format!("rcm-{id}"),"status":status,"killed":false})));
    }

    fn phase(id: &str) -> Option<RunPhase> {
        RunState::load(ROOT).get(id).map(|r| r.phase)
    }

    fn started_ids(host: &MockHost) -> Vec<String> {
        host.configuration_runs().into_iter().map(|r| r.1).collect()
    }

    fn errors(host: &MockHost) -> Vec<String> {
        host.notifications().into_iter().filter(|n| n.level == NotificationLevel::Error).map(|n| n.body).collect()
    }

    // ---- plan (test/DependencyOrchestrator.plan.test.ts) ----

    #[test]
    fn plan_flat_list_keeps_user_order_and_delays() {
        let cfgs = parsed(&[cc("a", &[("rcm:b", 5), ("rcm:c", 0)], None), cc("b", &[], None), cc("c", &[], None)]);
        assert_eq!(plan("a", &cfgs), PlanResult::Ok(vec!["b".into(), "c".into()]));
        assert_eq!(plan_steps("a", &cfgs).unwrap()[0], ("b".to_string(), 5));
    }

    #[test]
    fn plan_nested_walks_children_first() {
        let cfgs = parsed(&[cc("a", &[("rcm:b", 0)], None), cc("b", &[("rcm:c", 0)], None), cc("c", &[], None)]);
        assert_eq!(plan("a", &cfgs), PlanResult::Ok(vec!["c".into(), "b".into()]));
    }

    #[test]
    fn plan_cycle_reports_offending_ref_last() {
        let cfgs = parsed(&[cc("a", &[("rcm:b", 0)], None), cc("b", &[("rcm:a", 0)], None)]);
        assert_eq!(plan("a", &cfgs), PlanResult::Cycle(vec!["rcm:a".into(), "rcm:b".into(), "rcm:a".into()]));
    }

    #[test]
    fn plan_diamond_walks_shared_dep_once() {
        let cfgs = parsed(&[
            cc("a", &[("rcm:b", 0), ("rcm:c", 0)], None),
            cc("b", &[("rcm:d", 0)], None),
            cc("c", &[("rcm:d", 0)], None),
            cc("d", &[], None),
        ]);
        assert_eq!(plan("a", &cfgs), PlanResult::Ok(vec!["d".into(), "b".into(), "c".into()]));
    }

    #[test]
    fn plan_unresolved_and_vscode_refs_are_missing() {
        let cfgs = parsed(&[cc("a", &[("rcm:ghost", 0)], None)]);
        assert!(matches!(plan("a", &cfgs), PlanResult::Missing(m) if m.contains("rcm:ghost")));
        for r in ["launch:Foo", "task:npm::build"] {
            let cfgs = parsed(&[cc("a", &[(r, 0)], None)]);
            assert_eq!(plan("a", &cfgs), PlanResult::Missing(UNSUPPORTED_REF.to_string()));
        }
    }

    // ---- running chains ----

    #[test]
    fn chain_starts_dependency_first_and_root_after_ready() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        assert_eq!(started_ids(&host), ["rcm-b"]);
        assert_eq!(phase("a"), Some(RunPhase::Queued));
        assert!(host.storage().keys().any(|k| k.starts_with("orch/")));
        started("b");
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-a"]);
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")), "chain done");
        assert_eq!(phase("a"), Some(RunPhase::Starting));
    }

    #[test]
    fn delay_uses_timer() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 5)], None), cc("b", &[], None)]);
        state::set_now_for_test(1_000_000);
        start_with_deps(&project, "a").unwrap();
        assert_eq!(host.timers().get(CHAIN_TIMER), Some(&RUNNING_TIMEOUT_MS), "the start timeout, not a delay");
        started("b");
        assert_eq!(host.timers().get(CHAIN_TIMER), Some(&5000), "the start timeout gave way to the delay");
        assert_eq!(started_ids(&host), ["rcm-b"], "root waits for the delay");
        state::set_now_for_test(1_005_000);
        let e = host.fire_timer(CHAIN_TIMER).unwrap();
        controller::on_event(&e);
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-a"]);
        assert!(!host.timers().contains_key(CHAIN_TIMER), "no chain left, no timer");
    }

    #[test]
    fn already_running_dep_not_restarted() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 5)], None), cc("b", &[], None)]);
        controller::start(&project, "b").unwrap();
        started("b");
        start_with_deps(&project, "a").unwrap();
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-a"], "b once, then a without waiting out the delay");
        assert!(!host.timers().contains_key(CHAIN_TIMER));
    }

    fn detach(id: &str) {
        let mut st = RunState::load(ROOT);
        let mut rec = RunRecord::new(id, &format!("rcm-{id}"), RunPhase::Detached);
        rec.op_id = format!("old-op-{id}");
        st.upsert(rec);
        st.save();
    }

    #[test]
    fn detached_dependency_counts_as_running() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 5)], None), cc("b", &[], None)]);
        detach("b");
        start_with_deps(&project, "a").unwrap();
        assert_eq!(started_ids(&host), ["rcm-a"], "the detached b is not started again");
        assert_eq!(phase("b"), Some(RunPhase::Detached));
        assert!(!host.timers().contains_key(CHAIN_TIMER));
    }

    #[test]
    fn detached_members_and_dependencies_are_not_restarted_by_group_runs() {
        for sequential in [true, false] {
            let (host, project) = setup(vec![cc("a", &[("rcm:c", 0)], Some("G")), cc("b", &[], Some("G")), cc("c", &[], None)]);
            detach("b");
            detach("c");
            run_group(&project, "G", sequential).unwrap();
            started("a");
            assert_eq!(started_ids(&host), ["rcm-a"], "sequential {sequential}");
            assert_eq!((phase("b"), phase("c")), (Some(RunPhase::Detached), Some(RunPhase::Detached)));
        }
    }

    #[test]
    fn dependency_failure_aborts_and_skips_the_rest() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0), ("rcm:c", 0)], None), cc("b", &[], None), cc("c", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        exited("b", 3);
        assert_eq!(started_ids(&host), ["rcm-b"]);
        assert_eq!(phase("b"), Some(RunPhase::Failed));
        assert_eq!(phase("c"), Some(RunPhase::Skipped));
        assert_eq!(phase("a"), Some(RunPhase::Skipped));
        assert_eq!(errors(&host), ["Dependency \"Cfg b\" failed: exited with code 3. \"Cfg a\" was NOT started."]);
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")));
    }

    #[test]
    fn dependency_exiting_before_ready_aborts() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        exited("b", 0);
        assert_eq!(errors(&host).len(), 1);
        assert!(errors(&host)[0].contains("exited before it was ready"));
        assert_eq!(phase("a"), Some(RunPhase::Skipped));
    }

    #[test]
    fn dependency_that_cannot_start_aborts_naming_it() {
        let mut npm = cc("b", &[], None);
        npm["type"] = json!("npm");
        npm["typeOptions"] = json!({});
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), npm]);
        start_with_deps(&project, "a").unwrap();
        let e = errors(&host);
        assert!(e[0].starts_with("Dependency \"Cfg b\" failed:") && e[0].ends_with("\"Cfg a\" was NOT started."), "{e:?}");
        assert!(host.configuration_runs().is_empty());
        assert_eq!(phase("a"), Some(RunPhase::Skipped));
    }

    #[test]
    fn cycle_and_missing_start_nothing() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[("rcm:a", 0)], None), cc("m", &[("launch:X", 0)], None)]);
        let e = start_with_deps(&project, "a").unwrap_err();
        assert!(e.contains("Dependency cycle detected") && e.contains("rcm:a → rcm:b → rcm:a"), "{e}");
        assert_eq!(start_with_deps(&project, "m").unwrap_err(), UNSUPPORTED_REF);
        assert!(host.configuration_runs().is_empty());
        assert!(RunState::load(ROOT).records.is_empty());
    }

    #[test]
    fn start_timeout_aborts() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        state::set_now_for_test(1_000_000);
        start_with_deps(&project, "a").unwrap();
        assert_eq!(host.timers().get(CHAIN_TIMER), Some(&RUNNING_TIMEOUT_MS));
        state::set_now_for_test(1_000_000 + u64::from(RUNNING_TIMEOUT_MS));
        let e = host.fire_timer(CHAIN_TIMER).unwrap();
        controller::on_event(&e);
        assert!(errors(&host)[0].contains("did not reach running state within 120s"));
        assert_eq!(phase("a"), Some(RunPhase::Skipped));
    }

    #[test]
    fn started_with_run_output_counts_as_ready_without_patterns() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        start_with_deps(&project, "a").unwrap();
        started("b");
        assert_eq!(phase("b"), Some(RunPhase::Starting));
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-a"]);
    }

    #[test]
    fn stale_sweep_clears_chains() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        let _ = host::storage::set("heartbeat-ms", "1");
        controller::on_activate();
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/") && !k.starts_with("runs/")));
    }

    // ---- groups ----

    #[test]
    fn group_sequential_waits_for_ready() {
        let (host, project) = setup(vec![cc("a", &[], Some("G")), cc("b", &[], Some("G")), cc("c", &[], Some("G"))]);
        run_group(&project, "G", true).unwrap();
        assert_eq!(started_ids(&host), ["rcm-a"]);
        assert_eq!((phase("b"), phase("c")), (Some(RunPhase::Queued), Some(RunPhase::Queued)));
        started("a");
        assert_eq!(started_ids(&host), ["rcm-a", "rcm-b"]);
        started("b");
        started("c");
        assert_eq!(started_ids(&host), ["rcm-a", "rcm-b", "rcm-c"]);
        assert!(!host.timers().contains_key(CHAIN_TIMER), "no delays, chain done");
    }

    #[test]
    fn group_sequential_failure_skips_remaining() {
        let (host, project) = setup(vec![cc("a", &[], Some("G")), cc("b", &[], Some("G"))]);
        run_group(&project, "G", true).unwrap();
        exited("a", 1);
        assert_eq!(phase("b"), Some(RunPhase::Skipped));
        assert_eq!(started_ids(&host), ["rcm-a"]);
        assert!(errors(&host)[0].starts_with("Group \"G\": \"Cfg a\" failed to start"));
    }

    #[test]
    fn group_sequential_follows_tree_order_and_runs_deps_first() {
        // Sub-folders are rendered before the folder's own members.
        let (host, project) = setup(vec![cc("own", &[("rcm:dep", 0)], Some("G")), cc("sub", &[], Some("G/S")), cc("dep", &[], None)]);
        run_group(&project, "G", true).unwrap();
        started("sub");
        started("dep");
        started("own");
        assert_eq!(started_ids(&host), ["rcm-sub", "rcm-dep", "rcm-own"]);
    }

    #[test]
    fn group_parallel_starts_all_and_skips_running() {
        let (host, project) = setup(vec![cc("a", &[], Some("G")), cc("b", &[], Some("G"))]);
        controller::start(&project, "a").unwrap();
        run_group(&project, "G", false).unwrap();
        assert_eq!(started_ids(&host), ["rcm-a", "rcm-b"]);
    }

    #[test]
    fn group_parallel_waits_for_member_dependencies() {
        let (host, project) = setup(vec![cc("a", &[("rcm:d", 0)], Some("G")), cc("b", &[], Some("G")), cc("d", &[], None)]);
        run_group(&project, "G", false).unwrap();
        assert_eq!(started_ids(&host), ["rcm-d"]);
        started("d");
        assert_eq!(started_ids(&host), ["rcm-d", "rcm-a", "rcm-b"]);
    }

    #[test]
    fn stop_group_cancels_queued_chain() {
        let (host, project) = setup(vec![cc("a", &[], Some("G")), cc("b", &[], Some("G"))]);
        run_group(&project, "G", true).unwrap();
        stop_group(&project, "G").unwrap();
        assert_eq!(host.stopped_runs().len(), 1);
        assert!(RunState::load(ROOT).get("b").is_none());
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")));
    }

    #[test]
    fn stop_group_includes_detached_members() {
        let (host, project) = setup(vec![cc("a", &[], Some("G")), cc("b", &[], Some("G"))]);
        let op = controller::start(&project, "a").unwrap();
        let mut st = RunState::load(ROOT);
        st.get_mut("a").unwrap().phase = RunPhase::Detached;
        st.save();
        stop_group(&project, "G").unwrap();
        assert_eq!(host.stopped_runs(), [op]);
        assert_eq!(phase("a"), Some(RunPhase::Stopping));
    }

    #[test]
    fn run_of_a_detached_root_with_dependencies_is_refused() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        detach("a");
        let e = start_with_deps(&project, "a").unwrap_err();
        assert!(e.contains("Stop it first or Forget it"), "{e}");
        assert!(started_ids(&host).is_empty());
    }

    // ---- fix round: unlisted configurations, terminal runs, concurrent chains ----

    /// Like `setup`, with the IDE's list still empty (start_run: NotFound).
    fn unlisted(configs: Vec<Value>) -> (MockHost, Project) {
        let (host, project) = setup(configs);
        host.set_execution_configurations(Vec::new());
        (host, project)
    }

    #[test]
    fn unlisted_dependency_aborts_with_the_hint_only() {
        let (host, project) = unlisted(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        assert!(errors(&host).is_empty(), "{:?}", errors(&host));
        let h = host.project_notifications();
        assert_eq!(h.len(), 1);
        assert!(h[0].1.notification.body.contains("\"Cfg b\""));
        assert_eq!(h[0].1.actions[0].argument.as_deref(), Some("b"));
        assert_eq!(phase("a"), Some(RunPhase::Skipped));
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")));
    }

    #[test]
    fn unlisted_finals_after_dependencies_show_one_hint() {
        let (host, project) = setup(vec![cc("a", &[("rcm:d", 0)], Some("G")), cc("b", &[], Some("G")), cc("d", &[], None)]);
        run_group(&project, "G", false).unwrap();
        // The IDE forgets a and b before d is up.
        let only_d: Vec<_> = execution_list(&project).into_iter().filter(|c| c.launch.config.id == "rcm-d").collect();
        host.set_execution_configurations(only_d);
        started("d");
        assert!(errors(&host).is_empty(), "{:?}", errors(&host));
        let h = host.project_notifications();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].1.actions[0].argument.as_deref(), Some("a\nb"));
    }

    #[test]
    fn terminal_dependency_counts_as_ready() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        controller::run_in_terminal(&project, "b").unwrap();
        start_with_deps(&project, "a").unwrap();
        assert_eq!(started_ids(&host), ["rcm-a"]);
    }

    #[test]
    fn unrelated_roots_run_concurrently() {
        let (host, project) = setup(vec![
            cc("a", &[("rcm:x", 0)], None),
            cc("b", &[("rcm:y", 0)], None),
            cc("x", &[], None),
            cc("y", &[], None),
        ]);
        start_with_deps(&project, "a").unwrap();
        start_with_deps(&project, "b").unwrap();
        assert_eq!(started_ids(&host), ["rcm-x", "rcm-y"]);
        started("y");
        started("x");
        assert_eq!(started_ids(&host), ["rcm-x", "rcm-y", "rcm-b", "rcm-a"]);
        // The same root twice while its chain is active is refused.
        let (_h, project) = setup(vec![cc("a", &[("rcm:x", 0)], None), cc("x", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        assert!(start_with_deps(&project, "a").is_err());
    }

    #[test]
    fn shared_dep_is_started_once() {
        let (host, project) = setup(vec![cc("a", &[("rcm:x", 0)], None), cc("b", &[("rcm:x", 0)], None), cc("x", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        start_with_deps(&project, "b").unwrap();
        assert_eq!(started_ids(&host), ["rcm-x"]);
        started("x");
        assert_eq!(started_ids(&host), ["rcm-x", "rcm-a", "rcm-b"]);
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")));
    }

    // ---- final review: I1 chains after a reload, I2 timer budget ----

    /// The host drops every timer of a plugin it reloads (`clear_plugin`); the new instance
    /// activates with a fresh heartbeat.
    fn reload_dropping_timers(host: &MockHost) {
        for t in host.timers().into_keys() {
            host::cancel_schedule(&t);
        }
        state::new_instance_for_test();
        let _ = host::storage::set("heartbeat-ms", &state::now_ms().to_string());
        controller::on_activate();
    }

    fn fire_chain_timers(host: &MockHost) {
        for t in host.timers().into_keys().filter(|k| k.starts_with("orch")) {
            let e = host.fire_timer(&t).unwrap();
            controller::on_event(&e);
        }
    }

    #[test]
    fn reload_during_a_delay_rearms_the_chain() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 5)], None), cc("b", &[], None)]);
        state::set_now_for_test(1_000_000);
        start_with_deps(&project, "a").unwrap();
        started("b");
        reload_dropping_timers(&host);
        assert!(host.timers().keys().any(|k| k.starts_with("orch")), "re-armed: {:?}", host.timers());
        state::set_now_for_test(1_006_000);
        fire_chain_timers(&host);
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-a"], "the root starts after the delay");
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")));
    }

    #[test]
    fn reload_while_waiting_rearms_the_chain() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        state::set_now_for_test(1_000_000);
        start_with_deps(&project, "a").unwrap();
        reload_dropping_timers(&host);
        assert!(host.timers().keys().any(|k| k.starts_with("orch")), "re-armed: {:?}", host.timers());
        // b's run belongs to the earlier instance (detached, so up as far as the chain cares).
        fire_chain_timers(&host);
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-a"]);
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")));
    }

    #[test]
    fn a_stuck_chain_can_be_run_again_or_stopped_from_its_root() {
        // Run again once the chain is overdue (its timer is gone for good).
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 5), ("rcm:c", 0)], None), cc("b", &[], None), cc("c", &[], None)]);
        state::set_now_for_test(1_000_000);
        start_with_deps(&project, "a").unwrap();
        started("b");
        for t in host.timers().into_keys() {
            host::cancel_schedule(&t);
        }
        assert!(start_with_deps(&project, "a").is_err(), "not stuck yet: still refused");
        state::set_now_for_test(1_000_000 + 60_000);
        start_with_deps(&project, "a").unwrap();
        assert_eq!(started_ids(&host), ["rcm-b", "rcm-c"], "a fresh chain: b is up, c starts");
        // Stop on the root cancels a chain that is under way.
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        start_with_deps(&project, "a").unwrap();
        controller::stop(&project, "a").unwrap();
        assert!(host.storage().keys().all(|k| !k.starts_with("orch/")), "chain cancelled");
        assert!(RunState::load(ROOT).get("a").is_none());
        started("b");
        assert_eq!(started_ids(&host), ["rcm-b"], "the root is not started any more");
    }

    /// I2: the host allows 16 pending timers per plugin. Every chain and every stop shares one
    /// timer, so many chains with delays and Stop on many runs stay far below it.
    #[test]
    fn many_chains_and_stops_stay_within_the_timer_budget() {
        let mut configs = Vec::new();
        for i in 0..20 {
            configs.push(cc(&format!("r{i}"), &[(&format!("rcm:d{i}"), 3)], None));
            configs.push(cc(&format!("d{i}"), &[], None));
            configs.push(cc(&format!("s{i}"), &[], None));
        }
        let (host, project) = setup(configs);
        for i in 0..20 {
            start_with_deps(&project, &format!("r{i}")).unwrap();
            controller::start(&project, &format!("s{i}")).unwrap();
        }
        for i in 0..20 {
            started(&format!("d{i}"));
            controller::stop(&project, &format!("s{i}")).unwrap();
        }
        assert!(host.timers().len() <= 16, "{} timers: {:?}", host.timers().len(), host.timers());
        assert!(errors(&host).is_empty(), "{:?}", errors(&host));
        assert!((0..20).all(|i| phase(&format!("s{i}")) == Some(RunPhase::Stopping)));
        assert!((0..20).all(|i| phase(&format!("r{i}")) == Some(RunPhase::Queued)), "no chain aborted");
    }

    #[test]
    fn chains_of_a_closed_project_do_not_keep_the_timer_firing() {
        let (host, project) = setup(vec![cc("a", &[("rcm:b", 0)], None), cc("b", &[], None)]);
        state::set_now_for_test(1_000_000);
        start_with_deps(&project, "a").unwrap();
        host.set_project_root(None); // the project was closed
        state::set_now_for_test(1_000_000 + u64::from(RUNNING_TIMEOUT_MS) + 1);
        rearm();
        assert!(!host.timers().contains_key(CHAIN_TIMER), "{:?}", host.timers());
    }
}
