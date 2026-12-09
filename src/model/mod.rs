//! Pure, host-free model of `.vscode/run.json` (round-trip safe).

pub mod config;
pub mod keys;
pub mod run_file;

pub use config::{DependencyEntry, InvalidConfig, RunConfig};
pub use run_file::RunFile;

/// `version` written into newly created run.json files. Existing files keep theirs.
pub const SCHEMA_VERSION: &str = "1.1.0";

/// Configuration types of the VS Code extension.
pub const KNOWN_TYPES: [&str; 12] = [
    "npm",
    "spring-boot",
    "tomcat",
    "quarkus",
    "java",
    "python",
    "maven-goal",
    "gradle-task",
    "custom-command",
    "docker",
    "http-request",
    "go",
];
