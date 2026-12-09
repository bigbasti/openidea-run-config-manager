//! Re-attach after a reload: liveness check, control, exit poll (Task 24).

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{Event, ProcessOutput};
use serde_json::json;

use super::*;
use crate::caps;
use crate::launch::scripts::execution_list;
use crate::runs::controller::{self, on_activate, on_event};

const ROOT: &str = "/p";
const START: &str = "Wed Dec  9 10:00:00 2026";

fn cc(id: &str) -> serde_json::Value {
    json!({"id":id,"name":id,"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false}})
}

fn dk(id: &str, container: &str) -> serde_json::Value {
    json!({"id":id,"name":id,"type":"docker","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"containerId":container,"containerName":"db"}})
}

fn setup_on(p: Platform) -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["process:sh", "process:powershell", "project.read", "project.write", "events", "storage"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string(), "process:powershell".to_string()]);
    platform::set_for_test(p);
    let mut parent = cc("p");
    parent["dependsOn"] = json!([{"ref":"rcm:a","delaySeconds":0}]);
    let text = json!({"version":"1.1.0","configurations":[cc("a"), cc("b"), dk("d", "c1"), parent]}).to_string();
    host.add_file(".vscode/run.json", &text);
    let project = host.invocation().project().expect("project");
    host.set_execution_configurations(execution_list(&project));
    (host, project)
}

fn setup() -> (MockHost, Project) {
    setup_on(Platform::Mac)
}

/// Every shell script the plugin runs, answered by `f`.
fn answer(host: &MockHost, shell: &str, f: impl Fn(&str) -> String + 'static) -> Rc<RefCell<Vec<String>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process(shell, move |args, _| {
        let script = args.last().cloned().unwrap_or_default();
        s.borrow_mut().push(script.clone());
        Ok(ProcessOutput { status: Some(0), stdout: f(&script), stderr: String::new() })
    });
    seen
}

fn fire(host: &MockHost, id: &str) {
    let ev = host.fire_timer(id).unwrap_or_else(|| panic!("timer {id} not scheduled: {:?}", host.timers()));
    on_event(&ev);
}

/// Starts `id`, then a new plugin instance activates (a reload; the heartbeat is fresh).
fn start_and_reload(id: &str) -> RunRecord {
    controller::start(&host_project(), id).unwrap();
    state::new_instance_for_test();
    on_activate();
    RunState::load(ROOT).get(id).unwrap().clone()
}

fn host_project() -> Project {
    host::projects().unwrap().into_iter().find(|p| p.root().is_ok_and(|r| r == ROOT)).unwrap()
}

fn pid_file(host: &MockHost, file_id: &str, pid: u32, start: &str, nonce: &str) {
    host.add_external_file(&pid_path(ROOT, file_id).unwrap(), &format!("pid={pid}\nstart={start}\nnonce={nonce}\n"));
}

fn rec(id: &str) -> Option<RunRecord> {
    RunState::load(ROOT).get(id).cloned()
}

/// A re-attached run of `a` (pid 4242) and the scripts the shell saw; `alive` answers its liveness.
fn reattached(host: &MockHost, alive: Rc<RefCell<bool>>) -> Rc<RefCell<Vec<String>>> {
    let r = start_and_reload("a");
    pid_file(host, "rcm-a", 4242, START, &r.launch_nonce);
    let seen = answer(host, "sh", move |s| {
        if s.contains("kill -s TERM") {
            return if *alive.borrow() { "alive\n".into() } else { "gone\n".into() };
        }
        if *alive.borrow() { "k0=Wed Dec 9 10:00:00 2026\n".into() } else { "k0=\n".into() }
    });
    fire(host, CHECK_TIMER);
    assert!(rec("a").unwrap().is_reattached());
    seen
}

#[test]
fn pid_files_parse_and_normalize() {
    let i = parse_pid_file("pid=12\r\nstart=Wed Dec  9 10:00:00 2026 \nnonce=n\n").unwrap();
    assert_eq!(i, PidInfo { pid: 12, start: "Wed Dec 9 10:00:00 2026".into(), nonce: "n".into() });
    assert!(parse_pid_file("pid=x\nstart=a\nnonce=n").is_none());
    assert!(parse_pid_file("pid=0\nstart=a\nnonce=n").is_none());
    assert_eq!(parse_pid_file("pid=3\nstart=\nnonce=n").unwrap().start, "");
}

#[test]
fn activation_schedules_the_check_and_never_probes() {
    let (host, _) = setup();
    let r = start_and_reload("a");
    assert_eq!(r.phase, RunPhase::Detached);
    assert!(!r.launch_nonce.is_empty());
    assert!(host.timers().contains_key(CHECK_TIMER), "{:?}", host.timers());
    assert!(host.process_runs().is_empty());
}

#[test]
fn alive_with_the_same_start_time_is_reattached() {
    let (host, _) = setup();
    let r = start_and_reload("a");
    pid_file(&host, "rcm-a", 4242, START, &r.launch_nonce);
    let seen = answer(&host, "sh", |_| "k0=Wed Dec 9 10:00:00 2026\n".into());
    fire(&host, CHECK_TIMER);
    let after = rec("a").unwrap();
    assert_eq!(after.phase, RunPhase::Running);
    assert!(after.is_reattached());
    assert_eq!(after.control, Some(Control::Pid { main: Proc { pid: 4242, start: "Wed Dec 9 10:00:00 2026".into() }, watch: None }));
    assert_eq!(after.instance_id, state::instance_id());
    assert_eq!(seen.borrow().len(), 1, "one batched script");
    assert!(seen.borrow()[0].contains("echo \"k0=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p 4242 2>/dev/null)\""), "{:?}", seen.borrow());
    assert!(host.tasks().iter().any(|t| t.title == "Re-attaching runs"), "inside a task");
    assert!(host.timers().contains_key(POLL_TIMER));
    // A run started by this instance is not detached by a later activation of the same instance.
    on_activate();
    assert!(rec("a").unwrap().is_reattached());
}

#[test]
fn a_reused_pid_or_a_gone_process_is_dropped() {
    for out in ["k0=Thu Dec 10 08:00:00 2026\n", "k0=\n", ""] {
        let (host, _) = setup();
        let r = start_and_reload("a");
        pid_file(&host, "rcm-a", 4242, START, &r.launch_nonce);
        answer(&host, "sh", move |_| out.into());
        fire(&host, CHECK_TIMER);
        assert!(rec("a").is_none(), "{out:?}");
        assert!(host.notifications().is_empty(), "a normal end, no toast");
        assert!(!host.timers().contains_key(POLL_TIMER));
    }
}

#[test]
fn a_pid_file_of_another_launch_drops_the_record_without_probing() {
    let (host, _) = setup();
    start_and_reload("a");
    pid_file(&host, "rcm-a", 4242, START, "other");
    let seen = answer(&host, "sh", |_| String::new());
    fire(&host, CHECK_TIMER);
    assert!(rec("a").is_none());
    assert!(seen.borrow().is_empty());
}

#[test]
fn without_a_pid_file_or_nonce_the_record_stays_detached() {
    let (host, _) = setup();
    start_and_reload("a");
    // An old record (started before pid files): no nonce.
    let mut st = RunState::load(ROOT);
    let mut old = RunRecord::new("b", "rcm-b", RunPhase::Running);
    old.op_id = "op-old".into();
    old.instance_id = "old".into();
    st.upsert(old);
    st.save();
    state::new_instance_for_test();
    on_activate();
    pid_file(&host, "rcm-b", 4242, START, "");
    let seen = answer(&host, "sh", |_| "k0=Wed Dec 9 10:00:00 2026\n".into());
    fire(&host, CHECK_TIMER);
    assert_eq!(rec("a").unwrap().phase, RunPhase::Detached);
    assert_eq!(rec("b").unwrap().phase, RunPhase::Detached);
    assert!(seen.borrow().is_empty(), "nothing to probe");
    // A pid file without a start time (no `ps` at launch) is not trusted either.
    pid_file(&host, "rcm-a", 4242, "", &rec("a").unwrap().launch_nonce);
    schedule_check(ROOT);
    fire(&host, CHECK_TIMER);
    assert_eq!(rec("a").unwrap().phase, RunPhase::Detached);
    assert!(seen.borrow().is_empty());
}

fn docker_record(container: &str) {
    let mut st = RunState::load(ROOT);
    let mut r = RunRecord::new("d", "rcm-d", RunPhase::Running);
    r.op_id = "op-d".into();
    r.kind = "docker".into();
    r.container = container.into();
    r.instance_id = "old".into();
    st.upsert(r);
    st.save();
    state::write_heartbeat();
    on_activate();
    assert_eq!(rec("d").unwrap().phase, RunPhase::Detached);
}

#[test]
fn a_running_container_is_running_and_docker_stops_it() {
    let (host, project) = setup();
    docker_record("");
    let seen = answer(&host, "sh", |s| if s.contains("inspect") { "k0=true\n".into() } else { String::new() });
    fire(&host, CHECK_TIMER);
    let r = rec("d").unwrap();
    assert_eq!(r.phase, RunPhase::Running);
    assert_eq!(r.control, Some(Control::Docker { id: "c1".into() }), "the configuration's container");
    assert!(!r.is_reattached(), "a docker row is simply running");
    assert!(seen.borrow()[0].contains("inspect") && seen.borrow()[0].contains("{{.State.Running}}") && seen.borrow()[0].contains("c1"), "{:?}", seen.borrow());
    // The host lost the run: Stop goes to Docker.
    controller::stop(&project, "d").unwrap();
    assert!(rec("d").is_none());
    let last = seen.borrow().last().cloned().unwrap();
    assert!(last.contains("docker") && last.contains("stop") && last.contains("c1"), "{last}");
    assert!(host.tasks().iter().any(|t| t.title == "Stopping d"));
}

/// I5: Stop of a docker run the host still has: the host ends the script, and the plugin runs
/// `docker stop` itself (on Windows the host's forced kill skips the script's `finally`).
#[test]
fn stop_of_a_docker_run_also_stops_the_container() {
    for p in [Platform::Mac, Platform::Windows] {
        let (host, project) = setup_on(p);
        let shell = if p.is_windows() { "powershell" } else { "sh" };
        let seen = answer(&host, shell, |_| String::new());
        let op = controller::start(&project, "d").unwrap();
        controller::stop(&project, "d").unwrap();
        assert_eq!(host.stopped_runs(), [op], "{p:?}");
        assert_eq!(rec("d").unwrap().phase, RunPhase::Stopping, "the exit still comes from the host");
        let last = seen.borrow().last().cloned().unwrap_or_default();
        assert!(last.contains("docker") && last.contains("stop") && last.contains("c1"), "{p:?}: {last}");
        assert!(host.tasks().iter().any(|t| t.title == "Stopping d"), "{p:?}");
    }
}

/// I5: on Windows a docker run the IDE's own Stop button killed (`taskkill /F`, no `finally`)
/// still gets its container stopped.
#[test]
fn a_killed_docker_run_on_windows_stops_the_container() {
    let (host, project) = setup_on(Platform::Windows);
    let seen = answer(&host, "powershell", |_| String::new());
    let op = controller::start(&project, "d").unwrap();
    let n = seen.borrow().len();
    on_event(&Event::Other { kind: "run-exited".into(), data: json!({"id":op,"config":"rcm-d","status":1,"killed":true}).to_string() });
    assert!(rec("d").is_none());
    let after: Vec<String> = seen.borrow()[n..].to_vec();
    assert!(after.iter().any(|s| s.contains("docker") && s.contains("stop") && s.contains("c1")), "{after:?}");
    // Not on macOS/Linux (the script's trap stops it), and not twice after the plugin's own Stop.
    let (host, project) = setup_on(Platform::Mac);
    let seen = answer(&host, "sh", |_| String::new());
    let op = controller::start(&project, "d").unwrap();
    let n = seen.borrow().len();
    on_event(&Event::Other { kind: "run-exited".into(), data: json!({"id":op,"config":"rcm-d","status":143,"killed":true}).to_string() });
    assert_eq!(seen.borrow().len(), n);
}

/// M7: a hung `docker inspect` in the quiet exit poll is killed after a few seconds (so it never
/// runs into the host's call deadline) and counts as no answer, not as a miss.
#[test]
fn a_hung_docker_poll_is_capped_and_is_not_a_miss() {
    let (host, _) = setup();
    docker_record("");
    answer(&host, "sh", |s| if s.contains("inspect") { "k0=true\n".into() } else { String::new() });
    fire(&host, CHECK_TIMER);
    assert_eq!(rec("d").unwrap().control, Some(Control::Docker { id: "c1".into() }));
    state::set_now_for_test(1_000_000);
    let killed = crate::proc::test::hanging(1_000, "");
    fire(&host, POLL_TIMER);
    fire(&host, POLL_TIMER);
    assert!(killed.get(), "the docker call was capped");
    let r = rec("d").expect("still tracked");
    assert_eq!(r.poll_misses, 0, "no answer is not a miss");
    assert!(host.timers().contains_key(POLL_TIMER), "polling goes on");
}

#[test]
fn a_stopped_or_missing_container_is_dropped() {
    for out in ["k0=false\n", "k0=\n"] {
        let (host, _) = setup();
        docker_record("c9");
        let seen = answer(&host, "sh", move |_| out.into());
        fire(&host, CHECK_TIMER);
        assert!(rec("d").is_none(), "{out}");
        assert!(seen.borrow()[0].contains("c9"), "the run's own container first");
    }
}

#[test]
fn stop_of_a_reattached_run_kills_the_group_then_kills_it_hard() {
    let (host, project) = setup();
    let alive = Rc::new(RefCell::new(true));
    let seen = reattached(&host, alive.clone());
    // The host lost the operation (a reload): the plugin ends the process itself.
    crate::util::calls::fail_next_stop(openidea_plugin::Error::NotFound("no active run".into()));
    *alive.borrow_mut() = false;
    controller::stop(&project, "a").unwrap();
    let script = seen.borrow().last().cloned().unwrap();
    for part in [
        "t0=0; if s=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p 4242 2>/dev/null); set -- $s; [ \"$*\" = 'Wed Dec 9 10:00:00 2026' ]; then t0=1; kill -s TERM -- -4242 2>/dev/null || kill -s TERM 4242 2>/dev/null; fi",
        "i=0; while [ $i -lt 50 ] && alive; do sleep 0.1; i=$((i+1)); done",
        // KILL re-checks the start time first.
        "if [ \"$t0\" = 1 ]; then if s=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p 4242 2>/dev/null); set -- $s; [ \"$*\" = 'Wed Dec 9 10:00:00 2026' ]; then kill -s KILL -- -4242 2>/dev/null || kill -s KILL 4242 2>/dev/null;",
        "echo gone",
    ] {
        assert!(script.contains(part), "{part}\n---\n{script}");
    }
    assert!(rec("a").is_none(), "gone: removed");
    assert!(host.tasks().iter().any(|t| t.title == "Stopping a"));
    assert!(host.notifications().is_empty());
}

#[test]
fn windows_kill_uses_taskkill_tree_then_force() {
    let s = kill_script(&[Proc { pid: 77, start: "2026-12-09T10:00:00.0000000+01:00".into() }], Platform::Windows);
    for part in [
        "$p = Get-Process -Id 77 -ErrorAction SilentlyContinue; if ($p -and $p.StartTime.ToUniversalTime().ToString('o') -eq '2026-12-09T10:00:00.0000000+01:00') { $t0 = $true; taskkill /PID 77 /T 2>&1 | Out-Null }",
        "for ($i = 0; $i -lt 50 -and (Alive); $i++) { Start-Sleep -Milliseconds 100 }",
        "if ($p -and $p.StartTime.ToUniversalTime().ToString('o') -eq '2026-12-09T10:00:00.0000000+01:00') { taskkill /PID 77 /T /F 2>&1 | Out-Null }",
    ] {
        assert!(s.contains(part), "{part}\n---\n{s}");
    }
    let p = probe_script(&[Probe::Start(77), Probe::Docker("c1".into())], Platform::Windows);
    assert!(p.contains("$p = Get-Process -Id 77 -ErrorAction SilentlyContinue; if ($p) { 'k0=' + $p.StartTime.ToUniversalTime().ToString('o') } else { 'k0=' }"), "{p}");
    assert!(p.contains("'k1=' + ((& 'docker' 'inspect'") && p.contains("{{.State.Running}}"), "{p}");
}

#[test]
fn windows_reattach_reads_the_powershell_start_time() {
    let (host, _) = setup_on(Platform::Windows);
    let r = start_and_reload("a");
    pid_file(&host, "rcm-a", 4242, "2026-12-09T10:00:00.0000000+01:00", &r.launch_nonce);
    let seen = answer(&host, "powershell", |_| "k0=2026-12-09T10:00:00.0000000+01:00\r\n".into());
    fire(&host, CHECK_TIMER);
    assert!(rec("a").unwrap().is_reattached());
    assert!(seen.borrow()[0].contains("Get-Process -Id 4242"));
}

#[test]
fn a_process_that_survives_stop_is_stopping_until_the_poll_sees_it_end() {
    let (host, project) = setup();
    let alive = Rc::new(RefCell::new(true));
    reattached(&host, alive.clone());
    crate::util::calls::fail_next_stop(openidea_plugin::Error::NotFound("x".into()));
    controller::stop(&project, "a").unwrap();
    assert_eq!(rec("a").unwrap().phase, RunPhase::Stopping);
    *alive.borrow_mut() = false;
    fire(&host, POLL_TIMER);
    fire(&host, POLL_TIMER); // two misses in a row
    assert!(rec("a").is_none());
}

#[test]
fn stop_goes_through_the_host_when_it_still_has_the_run() {
    let (host, project) = setup();
    reattached(&host, Rc::new(RefCell::new(true)));
    let op = rec("a").unwrap().op_id;
    controller::stop(&project, "a").unwrap();
    assert!(host.stopped_runs().contains(&op));
    let r = rec("a").unwrap();
    assert_eq!(r.phase, RunPhase::Stopping);
    assert_eq!(r.control, None, "the host confirmed the operation");
}

#[test]
fn restart_of_a_reattached_run_stops_it_then_starts_it() {
    let (host, project) = setup();
    let alive = Rc::new(RefCell::new(true));
    reattached(&host, alive.clone());
    let before = rec("a").unwrap();
    crate::util::calls::fail_next_stop(openidea_plugin::Error::NotFound("x".into()));
    *alive.borrow_mut() = false;
    controller::restart(&project, "a").unwrap();
    let after = rec("a").unwrap();
    assert_ne!(after.op_id, before.op_id);
    assert_ne!(after.launch_nonce, before.launch_nonce);
    assert!(!after.is_reattached());
    assert_eq!(host.configuration_runs().len(), 2);
}

/// M2: a terminal run that was re-attached restarts as a terminal run.
#[test]
fn restart_of_a_reattached_terminal_run_starts_a_terminal_run() {
    let (host, project) = setup();
    controller::run_in_terminal(&project, "a").unwrap();
    host.finish_terminal("rcm:rcm-a");
    state::new_instance_for_test();
    on_activate();
    let r = rec("a").unwrap();
    pid_file(&host, "rcm-a", 4242, START, &r.launch_nonce);
    let alive = Rc::new(RefCell::new(true));
    let a2 = alive.clone();
    answer(&host, "sh", move |s| {
        if s.contains("kill -s TERM") {
            return "gone\n".into();
        }
        if *a2.borrow() { "k0=Wed Dec 9 10:00:00 2026\n".into() } else { "k0=\n".into() }
    });
    fire(&host, CHECK_TIMER);
    assert!(rec("a").unwrap().is_reattached());
    let before = crate::util::calls::terminals().len();
    *alive.borrow_mut() = false;
    controller::restart(&project, "a").unwrap();
    assert!(host.configuration_runs().is_empty(), "not a host run");
    assert_eq!(crate::util::calls::terminals().len(), before + 1, "a terminal run again");
    assert!(rec("a").unwrap().terminal);
}

#[test]
fn restart_waits_for_the_poll_when_the_process_lingers() {
    let (host, project) = setup();
    let alive = Rc::new(RefCell::new(true));
    reattached(&host, alive.clone());
    crate::util::calls::fail_next_stop(openidea_plugin::Error::NotFound("x".into()));
    controller::restart(&project, "a").unwrap();
    assert_eq!(rec("a").unwrap().phase, RunPhase::Stopping);
    assert_eq!(host.configuration_runs().len(), 1);
    *alive.borrow_mut() = false;
    fire(&host, POLL_TIMER);
    fire(&host, POLL_TIMER); // two misses in a row
    assert_eq!(host.configuration_runs().len(), 2, "started again");
    assert!(!rec("a").unwrap().is_reattached());
}

#[test]
fn the_poll_removes_ended_runs_and_keeps_live_ones() {
    let (host, _) = setup();
    let alive = Rc::new(RefCell::new(true));
    let seen = reattached(&host, alive.clone());
    let tasks = host.tasks().len();
    fire(&host, POLL_TIMER);
    assert!(rec("a").unwrap().is_reattached());
    assert_eq!(host.timers().get(POLL_TIMER), Some(&10_000), "polls again in 10 s");
    *alive.borrow_mut() = false;
    // One miss (a transient `ps` failure, say) keeps tracking it.
    fire(&host, POLL_TIMER);
    assert!(rec("a").unwrap().is_reattached(), "one miss is not an end");
    *alive.borrow_mut() = true;
    fire(&host, POLL_TIMER);
    *alive.borrow_mut() = false;
    fire(&host, POLL_TIMER);
    assert!(rec("a").is_some(), "a hit in between resets the count");
    fire(&host, POLL_TIMER);
    assert!(rec("a").is_none(), "two misses in a row: ended");
    assert!(host.notifications().is_empty(), "no Failed toast");
    assert!(!host.timers().contains_key(POLL_TIMER), "nothing left to poll");
    assert_eq!(seen.borrow().len(), 6, "one plain probe per poll");
    assert_eq!(host.tasks().len(), tasks, "the periodic poll never opens a progress task");
}

#[test]
fn host_events_of_its_operation_take_over_from_the_pid() {
    let (host, _) = setup();
    reattached(&host, Rc::new(RefCell::new(true)));
    let op = rec("a").unwrap().op_id;
    on_event(&Event::Other { kind: "run-output".into(), data: json!({"runId": op, "configId": "rcm-a", "stream": "stdout", "text": "x"}).to_string() });
    let r = rec("a").unwrap();
    assert_eq!((r.phase, r.control), (RunPhase::Running, None));
    // And its exit still clears it.
    on_event(&Event::Other { kind: "run-exited".into(), data: json!({"id": op, "config": "rcm-a", "status": 0, "killed": false}).to_string() });
    assert!(rec("a").is_none());
}

#[test]
fn a_reattached_run_is_detached_again_by_the_next_reload() {
    let (host, _) = setup();
    reattached(&host, Rc::new(RefCell::new(true)));
    state::new_instance_for_test();
    on_activate();
    let r = rec("a").unwrap();
    assert_eq!((r.phase, r.control), (RunPhase::Detached, None));
    assert!(host.timers().contains_key(CHECK_TIMER));
}

#[test]
fn one_check_timer_for_every_project() {
    let (host, _) = setup();
    host.add_project("/q");
    for root in [ROOT, "/q"] {
        let mut st = RunState::load(root);
        let mut r = RunRecord::new("x", "rcm-x", RunPhase::Detached);
        r.op_id = "op".into();
        st.upsert(r);
        st.save();
    }
    for _ in 0..5 {
        schedule_check(ROOT);
        schedule_check("/q");
    }
    let ours: Vec<String> = host.timers().into_keys().filter(|k| k.starts_with("reattach")).collect();
    assert_eq!(ours, [CHECK_TIMER]);
    // A project without detached runs schedules nothing.
    host::cancel_schedule(CHECK_TIMER);
    host.add_project("/r");
    schedule_check("/r");
    schedule_poll("/r");
    assert_eq!(host.timers().into_keys().filter(|k| k.starts_with("reattach")).count(), 0);
    // When it fires, every project is checked (one probe script each).
    let seen = answer(&host, "sh", |_| "k0=\n".into());
    schedule_check(ROOT);
    let mut st = RunState::load("/q");
    st.get_mut("x").unwrap().launch_nonce = "n".into();
    st.save();
    let mut st = RunState::load(ROOT);
    st.get_mut("x").unwrap().launch_nonce = "n".into();
    st.save();
    host.add_external_file(&pid_path(ROOT, "rcm-x").unwrap(), &format!("pid=7\nstart={START}\nnonce=n\n"));
    host.add_external_file(&pid_path("/q", "rcm-x").unwrap(), &format!("pid=8\nstart={START}\nnonce=n\n"));
    fire(&host, CHECK_TIMER);
    assert_eq!(seen.borrow().len(), 2, "{:?}", seen.borrow());
}

/// The real shell: a live process with a matching start time is re-attached, Stop ends it.
#[test]
fn real_shell_reattaches_and_stops_a_live_process() {
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    let (host, project) = setup();
    // A process group leader that init adopts (so it is reaped when it dies).
    let out = Command::new("/bin/sh").args(["-c", "set -m; sleep 30 >/dev/null 2>&1 & echo $!"]).process_group(0).output().unwrap();
    let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    let start = lstart_c(pid);
    assert!(!start.is_empty());
    let r = start_and_reload("a");
    pid_file(&host, "rcm-a", pid, &start, &r.launch_nonce);
    host.on_process("sh", |args, _| {
        let o = Command::new("/bin/sh").args(args).output().unwrap();
        Ok(ProcessOutput { status: o.status.code(), stdout: String::from_utf8_lossy(&o.stdout).into(), stderr: String::from_utf8_lossy(&o.stderr).into() })
    });
    fire(&host, CHECK_TIMER);
    assert!(rec("a").unwrap().is_reattached(), "{:?}", rec("a"));
    crate::util::calls::fail_next_stop(openidea_plugin::Error::NotFound("x".into()));
    controller::stop(&project, "a").unwrap();
    assert!(rec("a").is_none(), "{:?}", rec("a"));
    let gone = !Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().unwrap().success();
    if !gone {
        let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
    }
    assert!(gone, "the process was ended");
}

#[test]
fn real_shell_does_not_adopt_a_reused_pid() {
    use std::process::Command;
    let (host, _) = setup();
    let r = start_and_reload("a");
    // Our own (alive) pid, with another start time: a reused pid.
    pid_file(&host, "rcm-a", std::process::id(), "Mon Jan  1 00:00:00 2001", &r.launch_nonce);
    host.on_process("sh", |args, _| {
        let o = Command::new("/bin/sh").args(args).output().unwrap();
        Ok(ProcessOutput { status: o.status.code(), stdout: String::from_utf8_lossy(&o.stdout).into(), stderr: String::new() })
    });
    fire(&host, CHECK_TIMER);
    assert!(rec("a").is_none());
}

#[test]
fn a_reattached_dependency_counts_as_running_and_ready() {
    let (host, project) = setup();
    reattached(&host, Rc::new(RefCell::new(true)));
    let runs = host.configuration_runs().len();
    crate::runs::start_with_deps(&project, "p").unwrap();
    let started: Vec<String> = host.configuration_runs()[runs..].iter().map(|r| r.1.clone()).collect();
    assert_eq!(started, ["rcm-p"], "the re-attached dependency is not started again");
    assert!(rec("a").unwrap().is_reattached());
}

/// `ps -o lstart=` of `pid` as the plugin reads it (C locale, UTC).
fn lstart_c(pid: u32) -> String {
    let o = std::process::Command::new("ps").args(["-o", "lstart=", "-p", &pid.to_string()]).env("LC_ALL", "C").env("TZ", "UTC0").output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn wait_until(mut f: impl FnMut() -> bool) -> bool {
    for _ in 0..60 {
        if f() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().unwrap().success()
}

/// A run whose own env sets `TZ` and `LC_ALL` records the start time the plugin's probe (in the
/// IDE's env) reads back.
#[test]
fn real_start_time_does_not_depend_on_the_runs_tz_or_locale() {
    use crate::launch::{render_launch, LaunchSpec, PidFile};
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("rcm-tz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pid_file = dir.join("launch-x-rcm-a_pid").to_string_lossy().to_string();
    let spec = LaunchSpec {
        cwd: Word::lit(&dir.to_string_lossy()),
        env: vec![("TZ".into(), Word::lit("Pacific/Kiritimati")), ("LC_ALL".into(), Word::lit("de_DE.UTF-8")), ("LC_TIME".into(), Word::lit("de_DE.UTF-8"))],
        path_prepend: vec![],
        program: Word::lit("sleep"),
        args: vec![Word::lit("30")],
        files: vec![],
        on_exit: None,
    };
    let script = dir.join("s.sh");
    std::fs::write(&script, render_launch(&spec, "T", Platform::Mac, Some(&PidFile { path: pid_file.clone(), nonce: "n".into() }))).unwrap();
    let mut child = Command::new("/bin/sh").arg(&script).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let mut info = None;
    assert!(wait_until(|| {
        info = std::fs::read_to_string(&pid_file).ok().and_then(|t| parse_pid_file(&t)).filter(|i| !i.start.is_empty());
        info.is_some()
    }));
    let info = info.unwrap();
    let probe = Command::new("/bin/sh").args(["-c", &probe_script(&[Probe::Start(info.pid)], Platform::Mac)]).output().unwrap();
    let answers = parse_answers(&String::from_utf8_lossy(&probe.stdout));
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(answers.get(&0), Some(&info.start), "the run's TZ/LC_ALL must not change the recorded start time");
}

/// Stop ends the whole process group (a wrapper's children too), with dash and the default sh.
#[test]
fn real_group_kill_reaches_children_under_dash_and_sh() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut shells = vec!["/bin/sh"];
    if std::path::Path::new("/bin/dash").exists() {
        shells.push("/bin/dash");
    } else {
        eprintln!("notice: /bin/dash not present, group kill checked with /bin/sh only");
    }
    for shell in shells {
        // A group leader (the launch script's shell) with a child (the program).
        let mut leader = Command::new("/bin/sh").args(["-c", "sleep 300 & echo $!; wait"]).process_group(0).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(leader.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let child: u32 = line.trim().parse().unwrap();
        let pid = leader.id();
        let start = lstart_c(pid);
        // Reap the leader as soon as it dies (the host reaps its runs the same way).
        let reaper = std::thread::spawn(move || leader.wait());
        let out = Command::new(shell).args(["-c", &kill_script(&[Proc { pid, start }], Platform::Mac)]).output().unwrap();
        let child_gone = wait_until(|| !pid_alive(child));
        if !child_gone {
            let _ = Command::new("kill").args(["-KILL", &child.to_string()]).status();
            let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
        }
        let _ = reaper.join();
        assert!(child_gone, "{shell}: the group's child survived; stderr: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "gone", "{shell}");
    }
}
