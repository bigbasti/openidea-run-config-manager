//! Docker: attach to an existing container (`docker start -a <id>`); stopping the run also stops
//! the container. Port of `src/adapters/docker/DockerAdapter.ts` with the listing and inspect parts
//! of `services/DockerService.ts` ([`service`]), `containerMatch.ts` and `dockerConfigHealer.ts`
//! ([`heal`]) and the `refreshContainers` / `inspectContainer` messages of `EditorPanel.ts`.
//!
//! The VS Code extension polled `docker ps` every 3 s and drove start/stop through `DockerService`.
//! Here the container list is read when the dialog opens (streaming detection) and on
//! `refreshContainers`, and a run is an ordinary launch script: `LaunchSpec.on_exit` is the
//! `docker stop`. The auto-relink by container name ("heal") runs in [`Adapter::prepare`], before a
//! run, and writes run.json through `ConfigStore::mutate` (unknown keys preserved); listing and
//! tree pushes never touch Docker.
//! Not ported: the poller and its change events, the tree's "view logs" action (a Docker-specific
//! tree row action; the IDE tree has no per-type actions), the heal runner's attempted-guard and
//! the `docker` settings toggle (always on, no settings page).

use openidea_plugin::{host, LogLevel, NotificationLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::editor::{EditorActions, EditorSession};
use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::store::ConfigStore;
use crate::util::shell::Word;

pub mod heal;
pub mod service;

use heal::HealAction;
use service::ContainerSummary;

pub struct Docker;

/// The field whose options stream in (the spinner of the form).
const CONTAINER_FIELD: &str = "typeOptions.containerId";

fn stored_id(cfg: &RunConfig) -> &str {
    cfg.opt_str("containerId").trim()
}

/// What the detection context carries about a container listing.
fn listing_context(listing: &Result<Vec<ContainerSummary>, String>) -> Value {
    match listing {
        Ok(list) => json!({"containers": list.iter().map(ContainerSummary::to_json).collect::<Vec<_>>(), "dockerAvailable": true, "dockerError": null}),
        Err(e) => json!({"containers": [], "dockerAvailable": false, "dockerError": e}),
    }
}

fn list(project: &Project, title: &str) -> Result<Vec<ContainerSummary>, String> {
    let task = host::begin_task(title, true);
    service::list_containers(project, &task)
}

impl Adapter for Docker {
    fn kind(&self) -> &'static str {
        "docker"
    }

    fn label(&self) -> &'static str {
        "Docker"
    }

    fn needs_folder_pick(&self) -> bool {
        false
    }

    /// `detect()`: docker configs are user-initiated; the container list streams in
    /// ([`Adapter::detect_slow`]).
    fn detect(&self, _project: &Project, _folder: &str) -> Detection {
        Detection {
            defaults: json!({"type": "docker", "typeOptions": {"containerId": ""}}),
            context: json!({"containers": []}),
            pending: vec![CONTAINER_FIELD.to_string()],
        }
    }

    /// `detectStreaming`: one fresh `docker ps -a` (the dropdown reflects the world as of now).
    fn detect_slow(&self, project: &Project, _folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let listing = list(project, "Listing Docker containers");
        if let Err(e) = &listing {
            host::log(LogLevel::Warn, &format!("Docker container list refresh failed: {e}"));
        }
        emit(StreamingPatch { context_patch: listing_context(&listing), defaults_patch: None, resolved: vec![CONTAINER_FIELD.to_string()] });
    }

    /// `DockerTypeOptionsSchema`: a container must be picked.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let id = stored_id(cfg);
        if id.is_empty() {
            return vec![FieldError { field_key: CONTAINER_FIELD.into(), message: "Pick a container from the dropdown, or paste its id.".into() }];
        }
        if id.starts_with('-') {
            return vec![FieldError { field_key: CONTAINER_FIELD.into(), message: "A container id must not start with \"-\".".into() }];
        }
        vec![]
    }

    /// `docker start -a <id>` (attach: the run's output is the container's); the run's end or Stop
    /// runs `docker stop <id>`.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let id = stored_id(cfg);
        if id.is_empty() || id.starts_with('-') {
            return Err("Docker: no container selected. Pick a container in the form, or paste its id.".into());
        }
        let p = ctx.platform;
        let docker = || Word::lit(&p.tool("docker"));
        Ok(LaunchSpec {
            cwd: Word::lit(&p.join(&ctx.root, cfg.project_path())),
            env: vec![],
            path_prepend: vec![],
            program: docker(),
            args: ["start", "-a", id].iter().map(|a| Word::lit(a)).collect(),
            files: vec![],
            on_exit: Some((docker(), ["stop", id].iter().map(|a| Word::lit(a)).collect())),
        })
    }

    /// The auto-relink (`dockerConfigHealer`): a stale container id is replaced by the id of the
    /// container with the stored name, in run.json and for this launch; a live container's name is
    /// kept fresh. An unreachable Docker is reported and the saved id launches.
    fn prepare(&self, project: &Project, cfg: &RunConfig, _ctx: &LaunchCtx) -> Result<Option<RunConfig>, String> {
        if stored_id(cfg).is_empty() {
            return Ok(None);
        }
        let containers = list(project, &format!("Looking up the container of {}", cfg.name()))
            .map_err(|e| format!("{e} The saved container id of \"{}\" is used.", cfg.name()))?;
        let Some(action) = heal::plan_docker_heal(std::slice::from_ref(cfg), &containers).into_iter().next() else {
            return Ok(None);
        };
        let healed = healed_value(cfg, &action);
        match persist(project, &action) {
            Ok(()) => {}
            Err(e) => {
                let msg = format!("Couldn't save the new container of \"{}\" in run.json: {e}", cfg.name());
                host::log(LogLevel::Warn, &msg);
                host::notify(NotificationLevel::Warning, "Run Configurations", &msg);
            }
        }
        if let HealAction::Relink { config_name, container_name, new_container_id, old_container_id, .. } = &action {
            host::log(LogLevel::Info, &format!("Docker: \"{config_name}\" relinked {old_container_id} -> {new_container_id} ({container_name})"));
            host::notify(
                NotificationLevel::Info,
                "Run Configurations",
                &format!("Docker: \"{config_name}\" now points at the re-created container \"{container_name}\"."),
            );
            return RunConfig::from_value(healed).map(Some);
        }
        // A name backfill changes nothing for this launch.
        Ok(None)
    }

    fn editor_actions(&self) -> Option<&dyn EditorActions> {
        Some(&ACTIONS)
    }
}

/// `cfg` with `action` applied to its type options.
fn healed_value(cfg: &RunConfig, action: &HealAction) -> Value {
    let mut v = cfg.to_value();
    apply(&mut v, action);
    v
}

fn apply(v: &mut Value, action: &HealAction) {
    match action {
        HealAction::Relink { new_container_id, container_name, .. } => {
            v["typeOptions"]["containerId"] = json!(new_container_id);
            v["typeOptions"]["containerName"] = json!(container_name);
        }
        HealAction::BackfillName { container_name, .. } => v["typeOptions"]["containerName"] = json!(container_name),
    }
}

/// Writes `action` into run.json. A relink applies only while the stored id is still the one the
/// plan was made for (the user may have re-pointed the configuration meanwhile).
fn persist(project: &Project, action: &HealAction) -> Result<(), String> {
    ConfigStore::mutate(project, |file| {
        let Some(cfg) = file.find(action.config_id()) else { return Ok(()) };
        if let HealAction::Relink { old_container_id, .. } = action {
            if stored_id(&cfg) != old_container_id {
                return Ok(());
            }
        }
        let mut edited = cfg.to_value();
        apply(&mut edited, action);
        file.upsert(edited).map(|_| ())
    })
    .map(|_| ())
}

// ---- editor messages ----

struct Actions;
static ACTIONS: Actions = Actions;

fn set_listing(session: &mut EditorSession, listing: &Result<Vec<ContainerSummary>, String>) {
    session.merge_context(&listing_context(listing));
}

impl EditorActions for Actions {
    fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>> {
        if !matches!(cmd, "refreshContainers" | "inspectContainer") {
            return None;
        }
        let Some(project) = session.project() else { return Some(crate::adapters::java_shared::not_open_reply()) };
        let update = |s: &EditorSession| crate::adapters::java_shared::discover::schema_update(s);
        Some(match cmd {
            "refreshContainers" => {
                let listing = list(&project, "Listing Docker containers");
                set_listing(session, &listing);
                let mut replies = vec![update(session)];
                if let Err(e) = listing {
                    host::log(LogLevel::Warn, &format!("refreshContainers failed: {e}"));
                    replies.insert(0, json!({"cmd": "error", "message": e}));
                }
                replies
            }
            _ => {
                let id = msg.get("containerId").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let info = {
                    let task = host::begin_task("Inspecting the container", true);
                    service::inspect_container(&project, &task, &id)
                };
                session.merge_context(&json!({"selectedContainerId": id}));
                // Inspect does not refresh the summaries on its own; an unreachable Docker is
                // told by the form's banner (no second wait for the same outage).
                let listing = match &info {
                    Ok(_) => list(&project, "Listing Docker containers"),
                    Err(e) => {
                        host::log(LogLevel::Warn, &format!("inspectContainer failed: {e}"));
                        Err(e.clone())
                    }
                };
                if let Some(map) = session.context.as_object_mut() {
                    match info {
                        Ok(Some(i)) => map.insert("selectedContainerInfo".into(), i.to_json()),
                        _ => map.remove("selectedContainerInfo"),
                    };
                }
                set_listing(session, &listing);
                vec![update(session)]
            }
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_heal;
