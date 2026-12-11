//! Runtime adapters: detection, validation and launch of one configuration type.

use openidea_plugin::Project;
use serde_json::Value;

use crate::launch::{DebugKind, LaunchCtx, LaunchSpec, Variant};
use crate::model::RunConfig;

pub mod custom_command;
pub mod docker;
pub mod go;
pub mod gradle_task;
pub mod http_request;
pub mod java;
pub mod java_shared;
pub mod maven_goal;
pub mod npm;
pub mod python;
pub mod quarkus;
pub mod spring_boot;
pub mod tomcat;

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
    /// The debugger of `cfg` (`supportsDebug` / `getDebugConfig` of the TS adapter); `None` hides Debug.
    fn debugger(&self, _cfg: &RunConfig) -> Option<DebugKind> {
        None
    }
    /// The launch of the script's debug branch (`prepareLaunch({ debug: true })`, see
    /// [`crate::launch::DEBUG_ARG`]); `None` when the type has none (the main launch runs).
    fn debug_launch(&self, _cfg: &RunConfig, _ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        None
    }

    /// The start-time branch of the launch script for `v` (`--rcm-debug` selects it): the debug
    /// launch, the launch with JMX for the Monitor view, or both. `None`: no such branch (the
    /// default only knows [`Self::debug_launch`]).
    fn variant_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx, v: Variant) -> Option<Result<LaunchSpec, String>> {
        if !v.watched() && v.debug {
            self.debug_launch(cfg, ctx)
        } else {
            None
        }
    }

    /// Whether `cfg` can run with monitoring (`Run with Monitoring`: a JVM with JMX that the
    /// bundled monitor agent reads).
    fn monitorable(&self, _cfg: &RunConfig) -> bool {
        false
    }

    /// Whether `cfg` can run with the network monitor (`Run with Network Monitor`: the network
    /// agent in the application JVM). Spring Boot only, as in VS Code.
    fn net_monitorable(&self, _cfg: &RunConfig) -> bool {
        false
    }

    /// The JMX port `cfg` opens itself (Tomcat's `jmxPort`): monitoring uses it and adds no flags.
    fn own_jmx_port(&self, _cfg: &RunConfig) -> Option<u16> {
        None
    }
    /// `prepareLaunch` work that needs the machine (e.g. recomputing a classpath). Runs in `start`
    /// before the launch script is written; `Ok(Some(cfg))` replaces the configuration for this
    /// launch only. An error is reported and the stored configuration is launched.
    fn prepare(&self, _project: &Project, _cfg: &RunConfig, _ctx: &LaunchCtx) -> Result<Option<RunConfig>, String> {
        Ok(None)
    }
    /// Type-specific messages of the editor page, for types that have some.
    fn editor_actions(&self) -> Option<&dyn crate::editor::EditorActions> {
        None
    }
}

static REGISTRY: [&dyn Adapter; 12] = [
    &custom_command::CustomCommand,
    &npm::Npm,
    &spring_boot::SpringBoot,
    &java::Java,
    &quarkus::Quarkus,
    &maven_goal::MavenGoal,
    &gradle_task::GradleTask,
    &tomcat::Tomcat,
    &python::Python,
    &go::Go,
    &docker::Docker,
    &http_request::HttpRequest,
];

pub fn registry() -> &'static [&'static dyn Adapter] {
    &REGISTRY
}

#[cfg(test)]
thread_local! {
    static TEST_ADAPTERS: std::cell::RefCell<Vec<&'static dyn Adapter>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_HIDDEN: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Test hook: on this thread `kind` has no adapter (every type has one now; the "not supported"
/// paths are exercised through this).
#[cfg(test)]
pub fn hide_for_test(kind: &'static str) {
    TEST_HIDDEN.with(|t| t.borrow_mut().push(kind));
}

#[cfg(test)]
fn hidden(kind: &str) -> bool {
    TEST_HIDDEN.with(|t| t.borrow().contains(&kind))
}

/// Test hook: `a` takes precedence over the registry entry of the same kind on this thread.
#[cfg(test)]
pub fn register_for_test(a: &'static dyn Adapter) {
    TEST_ADAPTERS.with(|t| t.borrow_mut().push(a));
}

/// Every adapter (on test threads, the registered test adapters too).
pub fn all() -> Vec<&'static dyn Adapter> {
    #[allow(unused_mut)]
    let mut out: Vec<&'static dyn Adapter> = registry().to_vec();
    #[cfg(test)]
    out.retain(|a| !hidden(a.kind()));
    #[cfg(test)]
    TEST_ADAPTERS.with(|t| {
        for a in t.borrow().iter().rev() {
            if !out.iter().any(|b| b.kind() == a.kind()) {
                out.push(*a);
            }
        }
    });
    out
}

pub fn adapter(kind: &str) -> Option<&'static dyn Adapter> {
    #[cfg(test)]
    if hidden(kind) {
        return None;
    }
    #[cfg(test)]
    if let Some(a) = TEST_ADAPTERS.with(|t| t.borrow().iter().rev().copied().find(|a| a.kind() == kind)) {
        return Some(a);
    }
    registry().iter().copied().find(|a| a.kind() == kind)
}

const UNSUPPORTED_PREFIX: &str = "Running ";
const UNSUPPORTED_SUFFIX: &str = " configurations isn't supported in this build yet.";

/// What the user is told when a configuration's type has no adapter yet.
pub fn unsupported_message(kind: &str) -> String {
    format!("{UNSUPPORTED_PREFIX}{}{UNSUPPORTED_SUFFIX}", crate::model::type_label(kind))
}

/// Is `error` (possibly prefixed, e.g. `"<name>: "`) the [`unsupported_message`] of some type?
pub fn is_unsupported(error: &str) -> bool {
    error.ends_with(UNSUPPORTED_SUFFIX) && error.contains(UNSUPPORTED_PREFIX)
}

#[cfg(test)]
mod golden_coverage {
    #[test]
    fn every_registered_adapter_has_a_golden_context() {
        for a in super::registry() {
            let path = format!("{}/tests/golden/{}.context.json", env!("CARGO_MANIFEST_DIR"), a.kind());
            assert!(std::path::Path::new(&path).exists(), "missing golden context for {}: add `<type>_context_golden`", a.kind());
        }
    }
}
