//! Long-running processes under a progress task. A blocking `host::run_command` inside
//! `host::begin_task` gets one 60 s budget counted from the start of the call: the host kills the
//! process at the deadline and the plugin has no time left to fall back. Here the process runs
//! behind a `host::start` handle and is polled with `wait(1000)`; every poll reports progress,
//! which renews the task's budget, checks for cancellation and enforces our own time cap.

use openidea_plugin::host::{self, Chunk, Command, Task};
use openidea_plugin::{Error, ProcessOutput, Project};

use crate::runs::state::now_ms;
use crate::util::platform;

/// A started process (a `host::Child`, or a scripted one in tests).
pub trait Running {
    fn wait(&self, timeout_ms: u32) -> Result<Chunk, Error>;
    fn kill(&self) -> Result<(), Error>;
}

impl Running for host::Child {
    fn wait(&self, timeout_ms: u32) -> Result<Chunk, Error> {
        host::Child::wait(self, timeout_ms)
    }
    fn kill(&self) -> Result<(), Error> {
        host::Child::kill(self)
    }
}

/// Why a watched process gave no output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchError {
    /// The host refused or lost the process.
    Host(String),
    /// Our cap ran out; the process was killed. Carries what it wrote to stderr so far.
    TimedOut { stderr: String },
    /// The user cancelled the task; the process was killed.
    Cancelled,
}

/// Poll interval: each poll renews the task budget.
pub const POLL_MS: u32 = 1_000;

fn spawn(project: &Project, cmd: &Command) -> Result<Box<dyn Running>, Error> {
    #[cfg(test)]
    {
        crate::util::calls::hit("start");
        if let Some(r) = test::spawn(project, cmd) {
            return r;
        }
    }
    Ok(Box::new(host::start(cmd, Some(project))?))
}

/// Runs `script` through the platform shell (as `probe::run_script` does) under `task`, killing it
/// after `cap_ms`. A non-zero exit is not an error (inspect `status`).
pub fn run_script_watched(project: &Project, script: &str, task: &Task, cap_ms: u64) -> Result<ProcessOutput, WatchError> {
    watch(project, script, Some(task), cap_ms)
}

/// Like [`run_script_watched`] without a progress task (nothing shows in the status bar): for a
/// short periodic probe that must never run into the host's call deadline, however long the
/// program hangs. Keep `cap_ms` to a few seconds.
pub fn run_script_capped(project: &Project, script: &str, cap_ms: u64) -> Result<ProcessOutput, WatchError> {
    watch(project, script, None, cap_ms)
}

fn watch(project: &Project, script: &str, task: Option<&Task>, cap_ms: u64) -> Result<ProcessOutput, WatchError> {
    let p = platform::current();
    let cmd = Command::new(p.shell_program()).args(p.probe_args(script.trim_start_matches('\u{feff}')));
    let started = now_ms();
    let child = spawn(project, &cmd).map_err(|e| WatchError::Host(e.to_string()))?;
    let (mut stdout, mut stderr) = (String::new(), String::new());
    loop {
        let chunk = match child.wait(POLL_MS) {
            Ok(c) => c,
            Err(e) => {
                let _ = child.kill();
                return Err(WatchError::Host(e.to_string()));
            }
        };
        stdout.push_str(&chunk.stdout);
        stderr.push_str(&chunk.stderr);
        if let Some(status) = chunk.status {
            // -1: ended by a signal.
            return Ok(ProcessOutput { status: (status != -1).then_some(status), stdout, stderr });
        }
        let elapsed = now_ms().saturating_sub(started);
        if let Some(task) = task {
            task.report(0, None, Some(&format!("{}s", elapsed / 1000)));
            if task.is_cancelled() {
                let _ = child.kill();
                return Err(WatchError::Cancelled);
            }
        }
        if elapsed >= cap_ms {
            let _ = child.kill();
            return Err(WatchError::TimedOut { stderr });
        }
    }
}

#[cfg(test)]
pub mod test {
    //! Scripted processes: each `wait` returns the next chunk and advances the test clock.

    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::rc::Rc;

    use super::*;
    use crate::runs::state::set_now_for_test;

    /// How `spawn` behaves in tests.
    #[derive(Clone, Default)]
    pub enum Mode {
        /// Through `host::run_command`, so `MockHost::on_process` handlers answer (the default).
        #[default]
        RunCommand,
        /// The real `host::start` (the mock child ends at once with status 0).
        Real,
        /// The next chunks; `None` in a chunk's status keeps it running. Each wait advances the clock by `step_ms`.
        Scripted { chunks: Rc<RefCell<VecDeque<Chunk>>>, step_ms: u64, killed: Rc<Cell<bool>> },
    }

    thread_local! {
        static MODE: RefCell<Mode> = RefCell::new(Mode::default());
        static CLOCK: Cell<u64> = const { Cell::new(0) };
    }

    pub fn set_mode(m: Mode) {
        MODE.with(|x| *x.borrow_mut() = m);
    }

    /// A process that prints nothing and never ends; returns its "killed" flag.
    pub fn hanging(step_ms: u64, stderr: &str) -> Rc<Cell<bool>> {
        let killed = Rc::new(Cell::new(false));
        let chunks = VecDeque::from([Chunk { stdout: String::new(), stderr: stderr.into(), status: None }]);
        set_mode(Mode::Scripted { chunks: Rc::new(RefCell::new(chunks)), step_ms, killed: killed.clone() });
        killed
    }

    /// A process that writes `chunks` (one per wait), then ends with `status`.
    pub fn scripted(chunks: &[&str], status: i32, step_ms: u64) -> Rc<Cell<bool>> {
        let killed = Rc::new(Cell::new(false));
        let mut q: VecDeque<Chunk> = chunks.iter().map(|c| Chunk { stdout: (*c).into(), stderr: String::new(), status: None }).collect();
        q.push_back(Chunk { stdout: String::new(), stderr: String::new(), status: Some(status) });
        set_mode(Mode::Scripted { chunks: Rc::new(RefCell::new(q)), step_ms, killed: killed.clone() });
        killed
    }

    struct Done(Chunk);
    impl Running for Done {
        fn wait(&self, _t: u32) -> Result<Chunk, Error> {
            Ok(self.0.clone())
        }
        fn kill(&self) -> Result<(), Error> {
            Ok(())
        }
    }

    struct Script {
        chunks: Rc<RefCell<VecDeque<Chunk>>>,
        step_ms: u64,
        killed: Rc<Cell<bool>>,
    }
    impl Running for Script {
        fn wait(&self, _t: u32) -> Result<Chunk, Error> {
            let now = CLOCK.with(|c| {
                c.set(c.get() + self.step_ms);
                c.get()
            });
            set_now_for_test(now);
            let mut q = self.chunks.borrow_mut();
            // The last chunk repeats (a hanging process keeps running), without its output.
            let next = if q.len() > 1 {
                q.pop_front().unwrap()
            } else {
                let f = q.front_mut().unwrap();
                let c = f.clone();
                f.stdout.clear();
                f.stderr.clear();
                c
            };
            Ok(next)
        }
        fn kill(&self) -> Result<(), Error> {
            self.killed.set(true);
            Ok(())
        }
    }

    pub(super) fn spawn(project: &Project, cmd: &Command) -> Option<Result<Box<dyn Running>, Error>> {
        let mode = MODE.with(|m| m.borrow().clone());
        match mode {
            Mode::Real => None,
            Mode::RunCommand => Some(host::run_command(cmd, Some(project), None).map(|o| {
                Box::new(Done(Chunk { stdout: o.stdout, stderr: o.stderr, status: Some(o.status.unwrap_or(-1)) })) as Box<dyn Running>
            })),
            Mode::Scripted { chunks, step_ms, killed } => {
                CLOCK.with(|c| c.set(now_ms()));
                Some(Ok(Box::new(Script { chunks, step_ms, killed })))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn setup() -> (MockHost, Project) {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read"]);
        host.set_project_root(Some("/p"));
        platform::set_for_test(platform::Platform::Mac);
        crate::runs::state::set_now_for_test(1_000_000);
        let project = host.invocation().project().unwrap();
        (host, project)
    }

    #[test]
    fn collects_output_and_renews_the_budget_each_poll() {
        let (host, project) = setup();
        let killed = test::scripted(&["a", "b"], 0, 1_000);
        let task = host::begin_task("t", true);
        let out = run_script_watched(&project, "x", &task, 90_000).unwrap();
        assert_eq!((out.status, out.stdout.as_str()), (Some(0), "ab"));
        assert!(!killed.get());
        assert_eq!(host.tasks()[0].reports.len(), 2, "one report per unfinished poll");
    }

    #[test]
    fn kills_at_the_cap() {
        let (host, project) = setup();
        let killed = test::hanging(1_000, "Starting a Gradle Daemon\n");
        let task = host::begin_task("t", true);
        let e = run_script_watched(&project, "x", &task, 90_000).unwrap_err();
        assert_eq!(e, WatchError::TimedOut { stderr: "Starting a Gradle Daemon\n".into() });
        assert!(killed.get());
        assert_eq!(host.tasks()[0].reports.len(), 90);
    }

    #[test]
    fn cancel_kills() {
        let (host, project) = setup();
        let killed = test::hanging(1_000, "");
        let task = host::begin_task("t", true);
        host.cancel_tasks();
        assert_eq!(run_script_watched(&project, "x", &task, 90_000).unwrap_err(), WatchError::Cancelled);
        assert!(killed.get());
    }

    #[test]
    fn real_host_start_is_used_outside_test_scripts() {
        let (host, project) = setup();
        test::set_mode(test::Mode::Real);
        let task = host::begin_task("t", true);
        let out = run_script_watched(&project, "x", &task, 90_000).unwrap();
        test::set_mode(test::Mode::RunCommand);
        assert_eq!(out.status, Some(0));
        assert!(out.stdout.contains("started: sh"), "{}", out.stdout);
        assert!(host.process_runs().is_empty(), "no blocking run_command");
    }
}
