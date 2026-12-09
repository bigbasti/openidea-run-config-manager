//! Starting, stopping and tracking runs of configurations, with run state that survives idle reclaim.

pub mod config_cache;
pub mod controller;
pub mod orchestrator;
pub mod ready;
pub mod reattach;
pub mod unlisted;
pub mod state;

pub use controller::{forget, on_activate, on_event, restart, run_in_terminal, start, stop};
pub use orchestrator::{run_group, start_with_deps, stop_group};
pub use state::{RunPhase, RunRecord, RunState};
