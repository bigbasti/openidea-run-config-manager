//! Configurations OpenIDEA has not listed yet. `host::start_run` only finds configurations in the
//! IDE's cached list, which the IDE refreshes through its "Reload Run Configurations" action. The
//! plugin cannot run that action itself: the reload calls back into this (busy) plugin and the two
//! deadlock until the call budget kills the plugin. So a start that gets `NotFound` tells the user
//! to reload, with a button that runs the configuration in a terminal instead (`run-in-terminal`).
//!
//! The start error travels as a marked line (`<MARK><config id><SEP><name>`) through the
//! string errors of the controller, orchestrator and tree actions, so every start request (a group
//! run included) ends in one notification listing all its unlisted configurations.

use openidea_plugin::{host, NotificationAction, NotificationLevel, Project};

/// The hidden plugin command of the notification's button; its argument is config ids, one per line.
pub const RUN_IN_TERMINAL: &str = "run-in-terminal";
const MARK: &str = "\u{1}unlisted\u{1}";
const SEP: char = '\u{1}';
const TITLE: &str = "Run Configurations";

fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// The start error of a configuration the IDE does not list.
pub fn error(config_id: &str, name: &str) -> String {
    format!("{MARK}{}{SEP}{}", clean(config_id), clean(name))
}

/// `(config id, name)` of an [`error`] line, possibly prefixed (`"<name>: …"`).
pub fn parse(line: &str) -> Option<(String, String)> {
    let rest = &line[line.find(MARK)? + MARK.len()..];
    let (id, name) = rest.split_once(SEP)?;
    Some((id.to_string(), name.to_string()))
}

/// The notification body for `names`.
pub fn body(names: &[String]) -> String {
    let list = names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    if names.len() == 1 {
        format!("OpenIDEA hasn't loaded {list} yet. Run 'Reload Run Configurations' (Find Action), then start it again — or run it in a terminal now.")
    } else {
        format!("OpenIDEA hasn't loaded {list} yet. Run 'Reload Run Configurations' (Find Action), then start them again — or run them in a terminal now.")
    }
}

/// One notification for all `configs` (`(id, name)`), with a "Run in Terminal" button for them.
pub fn notify(project: &Project, configs: &[(String, String)]) {
    if configs.is_empty() {
        return;
    }
    let names: Vec<String> = configs.iter().map(|(_, n)| n.clone()).collect();
    let ids: Vec<&str> = configs.iter().map(|(i, _)| i.as_str()).collect();
    let text = body(&names);
    let action = NotificationAction::new("Run in Terminal", RUN_IN_TERMINAL).argument(ids.join("\n"));
    if project.notify(NotificationLevel::Info, TITLE, &text, std::slice::from_ref(&action)).is_err()
        && host::notify_with_actions(NotificationLevel::Info, TITLE, &text, &[action]).is_err()
    {
        host::notify(NotificationLevel::Info, TITLE, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_roundtrip_with_prefix_and_control_chars() {
        let e = error("a:b", "My\napp");
        assert_eq!(parse(&format!("My app: {e}")), Some(("a:b".into(), "My app".into())));
        assert_eq!(parse("plain failure"), None);
    }

    #[test]
    fn body_for_one_and_many() {
        assert_eq!(
            body(&["Queue Watcher".into()]),
            "OpenIDEA hasn't loaded \"Queue Watcher\" yet. Run 'Reload Run Configurations' (Find Action), then start it again — or run it in a terminal now."
        );
        assert!(body(&["a".into(), "b".into()]).starts_with("OpenIDEA hasn't loaded \"a\", \"b\" yet."));
    }
}
