//! Agent panel, layer 1: the permission policy for ACP tool calls and the OS sandbox
//! wraps (`sandbox-exec` profile on macOS, `bwrap` argv on Linux) that confine an agent
//! to its run snapshot. Pure std; no UI or Zed dependencies.

pub mod policy;
pub mod review;
pub mod sandbox;

#[cfg(test)]
mod tests;
