//! Test-only counters of expensive host calls (`run_command`, `start`, `find_files`, `sdks`), so
//! tests can assert that the start, listing and tree paths never probe the machine.

use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    static COUNTS: RefCell<BTreeMap<&'static str, u32>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn hit(name: &'static str) {
    COUNTS.with(|c| *c.borrow_mut().entry(name).or_default() += 1);
}

pub fn count(name: &str) -> u32 {
    COUNTS.with(|c| c.borrow().get(name).copied().unwrap_or(0))
}

pub fn reset() {
    COUNTS.with(|c| c.borrow_mut().clear());
}

/// A terminal session the plugin opened: `(key, title, program, args)`.
pub type Terminal = (String, String, String, Vec<String>);

thread_local! {
    static TERMINALS: RefCell<Vec<Terminal>> = const { RefCell::new(Vec::new()) };
    static STOP_ERROR: RefCell<Option<openidea_plugin::Error>> = const { RefCell::new(None) };
}

pub fn record_terminal(t: Terminal) {
    TERMINALS.with(|v| v.borrow_mut().push(t));
}

pub fn terminals() -> Vec<Terminal> {
    TERMINALS.with(|v| v.borrow().clone())
}

/// The next `host::stop_run` fails with `e` (the real host's `Invalid` the mock never returns).
pub fn fail_next_stop(e: openidea_plugin::Error) {
    STOP_ERROR.with(|s| *s.borrow_mut() = Some(e));
}

pub fn take_stop_error() -> Option<openidea_plugin::Error> {
    STOP_ERROR.with(|s| s.borrow_mut().take())
}
