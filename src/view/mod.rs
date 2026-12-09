//! The "Run Configurations" tool window: a web page (`web/tree.html`) fed with a JSON tree model.

pub mod commands;
pub mod tree;

pub use commands::{on_tree_message, NEW_GROUP_KEY};
pub use tree::{push_tree, tree_model};

/// The tool window's view id (`[[contributes.views]]`).
pub const VIEW: &str = "configs";

#[cfg(test)]
mod tests;
