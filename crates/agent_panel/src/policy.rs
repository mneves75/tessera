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

/// Decides a permission request from the tool call itself: its kind, its ACP `locations` and
/// its `raw_input`.
pub fn judge(
    mode: Mode,
    kind: Option<ToolKind>,
    snapshot: &Path,
    locations: &[PathBuf],
    raw_input: Option<&serde_json::Value>,
) -> Decision {
    decide(mode, kind, targets_inside(snapshot, locations, raw_input))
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

/// Whether every target of a tool call lies inside `snapshot`: each of its ACP `locations`,
/// and each path its `raw_input` names, since a call's locations can leave a target out. A
/// call with no location is not inside, nor is one whose input names a path that cannot be
/// checked (`~`, too long) or more paths than [`MAX_INPUT_PATHS`].
pub fn targets_inside(
    snapshot: &Path,
    locations: &[PathBuf],
    raw_input: Option<&serde_json::Value>,
) -> bool {
    if locations.is_empty() {
        return false;
    }
    let mut paths = locations.to_vec();
    if let Some(input) = raw_input
        && !input_paths(input, &mut paths)
    {
        return false;
    }
    inside(snapshot, &paths)
}

/// The most paths one tool call's input may name and still be judged.
pub const MAX_INPUT_PATHS: usize = 256;
/// Longer than this, a path in the input is not judged.
const MAX_INPUT_PATH_LEN: usize = 1024;

/// Adds to `paths` every string in `input` (values and object keys) that may name a path: an
/// absolute or `~` one, one with a `/` or a `..` part (spaces or not), or any single token,
/// which the agent would take from the snapshot. Only prose with neither `/` nor `..` is not
/// a path. `false` when one cannot be judged: a control character other than tab, newline or
/// carriage return (which count as spaces), a `~` path, an overlong one, too many.
fn input_paths(input: &serde_json::Value, paths: &mut Vec<PathBuf>) -> bool {
    let mut add = |text: &str| {
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        {
            return false;
        }
        let rooted = text.starts_with('/') || text.starts_with('~');
        let path_like = rooted
            || text.contains('/')
            || Path::new(text)
                .components()
                .any(|part| part == Component::ParentDir);
        if !path_like && (text.is_empty() || text.chars().any(char::is_whitespace)) {
            return true;
        }
        if text.starts_with('~') || text.len() > MAX_INPUT_PATH_LEN || paths.len() > MAX_INPUT_PATHS
        {
            return false;
        }
        paths.push(PathBuf::from(text));
        true
    };
    let mut values = vec![input];
    while let Some(value) = values.pop() {
        match value {
            serde_json::Value::String(text) => {
                if !add(text) {
                    return false;
                }
            }
            serde_json::Value::Array(items) => values.extend(items),
            serde_json::Value::Object(fields) => {
                for (key, value) in fields {
                    if !add(key) {
                        return false;
                    }
                    values.push(value);
                }
            }
            _ => {}
        }
    }
    true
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
