//! Agent panel, layer 1: the permission policy for ACP tool calls and the OS sandbox
//! wraps (`sandbox-exec` profile on macOS, `bwrap` argv on Linux) that confine an agent
//! to its run snapshot, and the run store that drives one ACP session under both.

pub mod policy;
pub mod review;
pub mod sandbox;
pub mod store;

#[cfg(test)]
mod tests;
