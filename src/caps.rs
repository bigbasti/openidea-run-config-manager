//! Capabilities granted to this plugin instance (from `Context::capabilities` at activation).

use std::cell::RefCell;

thread_local! {
    static GRANTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Records the granted capabilities. Every new instance is activated, so a thread-local suffices.
pub fn set(caps: &[String]) {
    GRANTED.with(|g| *g.borrow_mut() = caps.to_vec());
}

pub fn granted(cap: &str) -> bool {
    GRANTED.with(|g| g.borrow().iter().any(|c| c == cap))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_granted() {
        assert!(!granted("process:sh"));
        set(&["process:sh".to_string()]);
        assert!(granted("process:sh"));
        assert!(!granted("process:powershell"));
    }
}
