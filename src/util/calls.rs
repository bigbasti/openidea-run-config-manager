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
