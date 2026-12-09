//! The container listing and inspect parts of `DockerService.ts`: `docker ps -a` rows, the subset
//! of `docker inspect` the form shows, and the two calls that run them. Both go through
//! `probe::line` under a watched process with a short cap: `docker ps` hangs when the daemon is
//! down.

use openidea_plugin::host::Task;
use serde_json::{json, Map, Value};

use super::heal::container_id_matches;
use crate::probe;
use crate::proc::{run_script_watched, WatchError};

/// How long a Docker call may take before the daemon is considered unreachable.
pub const CAP_MS: u64 = 15_000;

/// Headline of every "Docker is not usable" message.
pub const UNAVAILABLE: &str = "Docker isn't running or isn't installed";

/// One container of `docker ps -a --format '{{json .}}'`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerSummary {
    /// Full id where possible.
    pub id: String,
    /// First name when there are aliases.
    pub name: String,
    pub image: String,
    /// `running`, `exited`, `paused`, `restarting`, `created` (lower case).
    pub state: String,
    /// Human-readable (`Up 3 hours`).
    pub status: String,
    /// Raw text such as `0.0.0.0:5432->5432/tcp`.
    pub ports: String,
}

impl ContainerSummary {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "image": self.image, "state": self.state, "status": self.status, "ports": self.ports})
    }
}

/// The part of `docker inspect` the info panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerInfo {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub created: String,
    /// `(host, container, protocol)`; `host` is empty when the port is not bound.
    pub ports: Vec<(String, String, String)>,
    /// `(source, destination, mode)`.
    pub volumes: Vec<(String, String, String)>,
    pub env: Vec<String>,
}

impl ContainerInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "image": self.image, "state": self.state, "created": self.created,
            "ports": self.ports.iter().map(|(h, c, p)| json!({"host": h, "container": c, "protocol": p})).collect::<Vec<_>>(),
            "volumes": self.volumes.iter().map(|(s, d, m)| json!({"source": s, "destination": d, "mode": m})).collect::<Vec<_>>(),
            "env": self.env,
        })
    }
}

/// `DockerService.find`: the listed container a stored (short or full) id names.
pub fn find<'a>(containers: &'a [ContainerSummary], stored_id: &str) -> Option<&'a ContainerSummary> {
    if stored_id.is_empty() {
        return None;
    }
    containers.iter().find(|c| container_id_matches(&c.id, stored_id))
}

/// The rows of `docker ps -a --no-trunc --format '{{json .}}'`. Malformed lines (Docker emits some
/// when containers vanish mid-listing) are skipped.
pub fn parse_ps(stdout: &str) -> Vec<ContainerSummary> {
    let text = |row: &Value, k: &str| row.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok().filter(Value::is_object))
        .map(|row| ContainerSummary {
            id: text(&row, "ID"),
            // `Names` is a comma-separated list when a container has aliases.
            name: text(&row, "Names").split(',').next().unwrap_or("").to_string(),
            image: text(&row, "Image"),
            state: text(&row, "State").to_lowercase(),
            status: text(&row, "Status"),
            ports: text(&row, "Ports"),
        })
        .collect()
}

fn extract_ports(ports: Option<&Value>) -> Vec<(String, String, String)> {
    let Some(Value::Object(ports)) = ports else { return vec![] };
    let mut out = Vec::new();
    for (spec, bindings) in ports {
        // `spec` is like `5432/tcp`.
        let (container, protocol) = spec.split_once('/').unwrap_or((spec, "tcp"));
        match bindings.as_array().filter(|b| !b.is_empty()) {
            None => out.push((String::new(), container.to_string(), protocol.to_string())),
            Some(bindings) => {
                for b in bindings {
                    let ip = b.get("HostIp").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("0.0.0.0");
                    let port = b.get("HostPort").and_then(Value::as_str).unwrap_or("");
                    out.push((format!("{ip}:{port}"), container.to_string(), protocol.to_string()));
                }
            }
        }
    }
    out
}

fn extract_mounts(mounts: Option<&Value>) -> Vec<(String, String, String)> {
    let Some(Value::Array(mounts)) = mounts else { return vec![] };
    let text = |m: &Value, k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
    mounts
        .iter()
        .map(|m| {
            let mode = text(m, "Mode").unwrap_or_else(|| if m.get("RW").and_then(Value::as_bool).unwrap_or(false) { "rw" } else { "ro" }.to_string());
            (text(m, "Source").or_else(|| text(m, "Name")).unwrap_or_default(), text(m, "Destination").unwrap_or_default(), mode)
        })
        .collect()
}

/// `docker inspect <id>` output as the form shows it; `None` when it is not an inspect document.
pub fn parse_inspect(stdout: &str) -> Option<ContainerInfo> {
    let doc: Value = serde_json::from_str(stdout).ok()?;
    let first = doc.as_array()?.first()?.as_object()?;
    let text = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
    let config = first.get("Config").and_then(Value::as_object);
    Some(ContainerInfo {
        id: text(first, "Id").unwrap_or_default(),
        name: text(first, "Name").unwrap_or_default().trim_start_matches('/').to_string(),
        image: config.and_then(|c| text(c, "Image")).unwrap_or_default(),
        state: first.get("State").and_then(Value::as_object).and_then(|s| text(s, "Status")).unwrap_or_else(|| "unknown".into()),
        created: text(first, "Created").unwrap_or_default(),
        ports: extract_ports(first.get("NetworkSettings").and_then(|n| n.get("Ports"))),
        volumes: extract_mounts(first.get("Mounts")),
        env: config
            .and_then(|c| c.get("Env"))
            .and_then(Value::as_array)
            .map(|e| e.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
    })
}

/// Runs `docker <args>` under `task`. Not usable (not installed, daemon down, no answer within
/// [`CAP_MS`], non-zero exit) is an error carrying the clear message of the dialog.
fn docker(project: &openidea_plugin::Project, task: &Task, args: &[&str]) -> Result<String, String> {
    let script = probe::line("docker", args);
    match run_script_watched(project, &script, task, CAP_MS) {
        Ok(out) if out.status == Some(0) => Ok(out.stdout),
        Ok(out) => {
            let why = out.stderr.trim();
            let code = out.status.map_or_else(|| "ended by a signal".to_string(), |c| format!("exit code {c}"));
            Err(if why.is_empty() { format!("{UNAVAILABLE} (docker {} failed, {code}).", args[0]) } else { format!("{UNAVAILABLE}: {why}") })
        }
        Err(WatchError::TimedOut { .. }) => Err(format!("{UNAVAILABLE} (docker {} did not answer within {} s).", args[0], CAP_MS / 1000)),
        Err(WatchError::Cancelled) => Err("Docker lookup was cancelled.".into()),
        Err(WatchError::Host(m)) => Err(format!("{UNAVAILABLE} ({m}).")),
    }
}

/// `DockerService.poll`: `docker ps -a --no-trunc` (`--no-trunc` is what makes stored short ids
/// prefix the reported ones).
pub fn list_containers(project: &openidea_plugin::Project, task: &Task) -> Result<Vec<ContainerSummary>, String> {
    docker(project, task, &["ps", "-a", "--no-trunc", "--format", "{{json .}}"]).map(|out| parse_ps(&out))
}

/// `DockerService.inspect`. `Ok(None)`: no such container (or not parseable).
pub fn inspect_container(project: &openidea_plugin::Project, task: &Task, id: &str) -> Result<Option<ContainerInfo>, String> {
    // The id is a plain argument, but an option-looking one would still be read as a flag.
    if id.is_empty() || id.starts_with('-') {
        return Ok(None);
    }
    match docker(project, task, &["inspect", id]) {
        Ok(out) => Ok(parse_inspect(&out)),
        // A missing container is an answer, not an outage.
        Err(e) if e.contains("No such") => Ok(None),
        Err(e) => Err(e),
    }
}
