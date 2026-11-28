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

/// Decides a permission request. `inside` says every path the tool call names lies in the
/// snapshot; the sandbox also lets the agent read system paths and its own config (its
/// login), so a read, search or edit is allowed unasked only when `inside` holds. A tool
/// call that names no path is not known to be inside. A missing kind is unknown and asks.
pub fn decide(mode: Mode, kind: Option<ToolKind>, inside: bool) -> Decision {
    match kind {
        Some(ToolKind::Think) => Decision::Allow,
        Some(ToolKind::Read | ToolKind::Search) if inside => Decision::Allow,
        Some(ToolKind::Read | ToolKind::Search) => Decision::AskUser,
        Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) => match mode {
            Mode::Perguntar => Decision::Deny,
            Mode::Editar if inside => Decision::Allow,
            Mode::Editar => Decision::AskUser,
        },
        // The agent must not leave the mode the user picked.
        Some(ToolKind::SwitchMode) => Decision::Deny,
        Some(ToolKind::Execute | ToolKind::Fetch | ToolKind::Other) | None => Decision::AskUser,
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

/// `path` with `..` removed lexically and its deepest existing ancestor's symlinks
/// resolved; `None` if `..` climbs past the root or nothing resolves.
fn resolve(path: &Path) -> Option<PathBuf> {
    let mut lexical = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                if !lexical.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => lexical.push(other),
        }
    }
    let mut missing = Vec::new();
    let mut existing = lexical.as_path();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return Some(
                missing
                    .iter()
                    .rev()
                    .fold(real, |acc: PathBuf, part| acc.join(part)),
            );
        }
        missing.push(existing.file_name()?.to_owned());
        existing = existing.parent()?;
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
