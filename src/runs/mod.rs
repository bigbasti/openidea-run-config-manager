//! Starting, stopping and tracking runs of configurations, with run state that survives idle reclaim.

pub mod controller;
pub mod ready;
pub mod reload;
pub mod state;

pub use controller::{on_activate, on_event, restart, start, stop};
pub use state::{RunPhase, RunRecord, RunState};
