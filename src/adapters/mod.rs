//! Runtime adapters: detection, validation and launch of one configuration type.

use openidea_plugin::Project;
use serde_json::Value;

use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::RunConfig;

pub mod custom_command;

/// `DetectionResult` of `RuntimeAdapter.ts`.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub defaults: Value,
    pub context: Value,
    pub pending: Vec<String>,
}

/// `StreamingPatch` of `RuntimeAdapter.ts`.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamingPatch {
    pub context_patch: Value,
    pub defaults_patch: Option<Value>,
    pub resolved: Vec<String>,
}

/// One entry of `fieldErrors` in `protocol.ts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    pub field_key: String,
    pub message: String,
}

pub trait Adapter: Sync {
    fn kind(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn icon(&self) -> &'static str;
    fn needs_folder_pick(&self) -> bool {
        true
    }
    fn detect(&self, project: &Project, folder: &str) -> Detection;
    fn detect_slow(&self, _project: &Project, _folder: &str, _emit: &mut dyn FnMut(StreamingPatch)) {}
    fn validate(&self, _cfg: &RunConfig) -> Vec<FieldError> {
        vec![]
    }
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String>;
    fn watch_launch(&self, _cfg: &RunConfig, _ctx: &LaunchCtx) -> Option<LaunchSpec> {
        None
    }
}

static REGISTRY: [&dyn Adapter; 1] = [&custom_command::CustomCommand];

pub fn registry() -> &'static [&'static dyn Adapter] {
    &REGISTRY
}

pub fn adapter(kind: &str) -> Option<&'static dyn Adapter> {
    registry().iter().copied().find(|a| a.kind() == kind)
}
