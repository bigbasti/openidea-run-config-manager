//! Keeping OpenIDEA's run configuration list current. `host::start_run` only finds configurations the
//! IDE has listed, and the IDE re-lists them only when its "Reload Run Configurations" action
//! (`run.reloadConfigs`) runs. With the optional `ide.commands` grant the plugin runs that action
//! itself; without it the user is asked to.

use openidea_plugin::{host, LogLevel, Project};

use super::state::now_ms;
use crate::caps;
use crate::util::hash::fnv1a64_hex;

/// The IDE action that re-reads every plugin's run configurations.
pub const RELOAD_ACTION: &str = "run.reloadConfigs";
/// The optional capability that allows running IDE actions.
pub const CAPABILITY: &str = "ide.commands";
/// At most one reload per project in this period.
pub const DEBOUNCE_MS: u64 = 1_000;
/// Delay before starting again after a reload (the IDE reloads asynchronously).
pub const RETRY_MS: u32 = 700;
/// Start attempts after the first one.
pub const MAX_RETRIES: u32 = 3;

/// Shown when a configuration is not in the IDE's list and the plugin may not reload it.
pub const RELOAD_HINT: &str = "OpenIDEA hasn't loaded this configuration yet. Run 'Reload Run Configurations' (Find Action, ⌘⇧A / Ctrl+Shift+A) and try again — or allow the optional ide.commands permission so the plugin does this for you.";

/// Is `error` (possibly prefixed with `"<name>: "`) the [`RELOAD_HINT`]?
pub fn is_reload_hint(error: &str) -> bool {
    error.ends_with(RELOAD_HINT)
}

fn stamp_key(root: &str) -> String {
    format!("reload-ms/{}", fnv1a64_hex(root))
}

/// Runs "Reload Run Configurations" for `project` when `ide.commands` is granted and no reload ran
/// in the last second. Failures are logged only. `true` when the action ran.
pub fn reload_ide_configs(project: &Project) -> bool {
    if !caps::granted(CAPABILITY) {
        return false;
    }
    let Ok(root) = project.root() else { return false };
    let key = stamp_key(&root);
    let now = now_ms();
    let last = host::storage::get(&key).ok().flatten().and_then(|t| t.trim().parse::<u64>().ok());
    if last.is_some_and(|l| now.saturating_sub(l) < DEBOUNCE_MS) {
        return false;
    }
    let _ = host::storage::set(&key, &now.to_string());
    match host::execute_command(RELOAD_ACTION, None) {
        Ok(_) => true,
        Err(e) => {
            host::log(LogLevel::Warn, &format!("{RELOAD_ACTION}: {e}"));
            false
        }
    }
}

/// Timer id of start attempt `attempt` of `config_id` in the project at `root`.
pub fn retry_timer(root: &str, config_id: &str, attempt: u32) -> String {
    format!("retry-start:{}:{config_id}:{attempt}", fnv1a64_hex(root))
}

/// `(root hash, config id, attempt)` of a [`retry_timer`] id.
pub fn parse_retry_timer(id: &str) -> Option<(&str, &str, u32)> {
    let rest = id.strip_prefix("retry-start:")?;
    let (hash, rest) = rest.split_once(':')?;
    let (config_id, attempt) = rest.rsplit_once(':')?;
    Some((hash, config_id, attempt.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_timer_roundtrip_with_colons_in_id() {
        let id = retry_timer("/p", "a:b", 2);
        assert_eq!(parse_retry_timer(&id), Some((fnv1a64_hex("/p").as_str(), "a:b", 2)));
        assert_eq!(parse_retry_timer("heartbeat"), None);
    }
}
