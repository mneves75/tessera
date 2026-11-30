//! Permission decisions for agent tool calls (KTD6).

use std::path::{Component, Path, PathBuf};

/// The mode the user picked for the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Ask-only: the agent may read and think, never change the snapshot.
    Perguntar,
    /// The agent may edit the snapshot.
    Editar,
}

/// Mirrors ACP's `ToolKind`, kept as our own type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    SwitchMode,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    AskUser,
}

/// Decides a permission request from the call's kind. Every call the policy does not refuse
/// asks: a read, search or edit included, since nothing checked before a tool runs binds the
/// file it then opens (the sandbox also lets an agent read system paths and its own login).
/// A mode switch, and any change in Perguntar, is refused.
pub fn decide(mode: Mode, kind: Option<ToolKind>) -> Decision {
    match kind {
        Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) if mode == Mode::Perguntar => {
            Decision::Deny
        }
        // The agent must not leave the mode the user picked.
        Some(ToolKind::SwitchMode) => Decision::Deny,
        _ => Decision::AskUser,
    }
}

/// Whether every one of `paths` (relative ones taken from `snapshot`) lies inside
/// `snapshot` once `..` and symlinks are resolved. No paths is not inside.
pub fn inside(snapshot: &Path, paths: &[PathBuf]) -> bool {
    let Ok(root) = std::fs::canonicalize(snapshot) else {
        return false;
    };
    !paths.is_empty()
        && paths
            .iter()
            .all(|path| resolve(&snapshot.join(path)).is_some_and(|p| p.starts_with(&root)))
}

/// `path` with its deepest existing ancestor's symlinks resolved; `None` if it has a `..`
/// (the OS follows a link before climbing, so `..` is never resolved lexically), or an entry
/// on the way exists but does not resolve (a dangling link), or a lookup fails for any reason
/// but the entry's absence: only an entry known to be missing is taken as a new file.
fn resolve(path: &Path) -> Option<PathBuf> {
    if path.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(_) => {
                let real = std::fs::canonicalize(existing).ok()?;
                return Some(
                    missing
                        .iter()
                        .rev()
                        .fold(real, |acc: PathBuf, part| acc.join(part)),
                );
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(existing.file_name()?.to_owned());
                existing = existing.parent()?;
            }
            Err(_) => return None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermOption {
    pub id: String,
    pub kind: OptionKind,
}

/// Picks the option id that carries out a decision. Allowing uses only `AllowOnce`,
/// never `AllowAlways`. Denying prefers `RejectOnce`, then `RejectAlways`. `None`
/// means no fitting option exists and the caller cancels the request.
pub fn pick_option(options: &[PermOption], allow: bool) -> Option<&str> {
    let find = |kind| {
        options
            .iter()
            .find(|o| o.kind == kind)
            .map(|o| o.id.as_str())
    };
    if allow {
        find(OptionKind::AllowOnce)
    } else {
        find(OptionKind::RejectOnce).or_else(|| find(OptionKind::RejectAlways))
    }
}
