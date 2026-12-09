//! `containerMatch.ts` and `dockerConfigHealer.ts`: matching a stored container id against the
//! listing, and the pure decision of repairing a configuration whose stored id went stale.
//!
//! Docker issues a new id every time a container is re-created; names survive. The caller
//! (`Adapter::prepare`, before a run) applies the plan through `ConfigStore::mutate`.

use crate::model::RunConfig;

use super::service::ContainerSummary;

/// Docker reports full 64-char ids, but users routinely save the 12-char short form. Compare
/// prefixes, both ways (a defensive symmetry; `docker ps --no-trunc` only yields the full id).
/// Both sides must be non-empty: a blank reported id would otherwise match every stored id.
pub fn container_id_matches(summary_id: &str, stored_id: &str) -> bool {
    if summary_id.is_empty() || stored_id.is_empty() {
        return false;
    }
    summary_id.starts_with(stored_id) || stored_id.starts_with(summary_id)
}

/// What to change in one configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HealAction {
    /// The stored id is stale: point the configuration at the container of the same name.
    Relink { config_id: String, config_name: String, old_container_id: String, new_container_id: String, container_name: String },
    /// The container exists: keep the durable name key fresh (also after a `docker rename`).
    BackfillName { config_id: String, container_name: String },
}

impl HealAction {
    pub fn config_id(&self) -> &str {
        match self {
            HealAction::Relink { config_id, .. } | HealAction::BackfillName { config_id, .. } => config_id,
        }
    }
}

/// `planDockerHeal`: at most one action per Docker configuration. A configuration without a stored
/// id, a stale one without a stored name, and a name carried by zero or several containers are
/// left alone (never guess).
pub fn plan_docker_heal(configs: &[RunConfig], containers: &[ContainerSummary]) -> Vec<HealAction> {
    let mut out = Vec::new();
    for config in configs {
        if config.kind() != "docker" {
            continue;
        }
        // run.json is hand-editable: both fields are trimmed on both sides of every comparison.
        let stored_id = config.opt_str("containerId").trim();
        // Load-bearing: with a blank id nothing matches and the stale branch would relink a
        // configuration the user never pointed at a container.
        if stored_id.is_empty() {
            continue;
        }
        let stored_name = config.opt_str("containerName").trim();
        if let Some(live) = super::service::find(containers, stored_id) {
            let live_name = live.name.trim();
            if !live_name.is_empty() && live_name != stored_name {
                out.push(HealAction::BackfillName { config_id: config.id().to_string(), container_name: live_name.to_string() });
            }
            continue;
        }
        if stored_name.is_empty() {
            continue;
        }
        let by_name: Vec<&ContainerSummary> = containers.iter().filter(|c| c.name.trim() == stored_name).collect();
        if by_name.len() != 1 {
            continue;
        }
        out.push(HealAction::Relink {
            config_id: config.id().to_string(),
            config_name: config.name().to_string(),
            old_container_id: stored_id.to_string(),
            new_container_id: by_name[0].id.clone(),
            container_name: by_name[0].name.trim().to_string(),
        });
    }
    out
}
