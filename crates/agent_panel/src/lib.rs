//! Agent panel, layer 1: the permission policy for ACP tool calls and the OS sandbox
//! wraps (`sandbox-exec` profile on macOS, `bwrap` argv on Linux) that confine an agent
//! to its run snapshot, and the run store that drives one ACP session under both.

pub mod composer;
pub mod install;
pub mod no_node;
pub mod panel;
pub mod permission;
pub mod policy;
pub mod review;
pub mod review_view;
pub mod sandbox;
pub mod store;
pub mod thread_view;

#[cfg(test)]
mod tests;
