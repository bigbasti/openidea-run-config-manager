//! Test helper shared by the Quarkus test modules.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::ProcessOutput;

/// A shell that answers scripts by exact text (`""` and exit 1 for anything else); records them.
pub fn scripted(host: &MockHost, answers: &[(&str, &str)]) -> Rc<RefCell<Vec<String>>> {
    let answers: Vec<(String, String)> = answers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    host.on_process("sh", move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script.clone());
        Ok(match answers.iter().find(|(k, _)| *k == script) {
            Some((_, v)) => ProcessOutput { status: Some(0), stdout: v.clone(), stderr: String::new() },
            None => ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() },
        })
    });
    seen
}
