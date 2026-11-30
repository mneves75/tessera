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

/// Decides a permission request. `verified` says the call's input matches its kind's schema
/// and every path it names lies in the snapshot ([`verified`]); the sandbox also lets the agent
/// read system paths and its own config (its login), so a read, search or edit is allowed
/// unasked only when `verified` holds. Everything else asks, a missing kind included; a mode
/// switch, and any change in Perguntar, is refused.
pub fn decide(mode: Mode, kind: Option<ToolKind>, verified: bool) -> Decision {
    match kind {
        Some(ToolKind::Read | ToolKind::Search) if verified => Decision::Allow,
        Some(ToolKind::Edit) if mode == Mode::Editar && verified => Decision::Allow,
        Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) if mode == Mode::Perguntar => {
            Decision::Deny
        }
        // The agent must not leave the mode the user picked.
        Some(ToolKind::SwitchMode) => Decision::Deny,
        _ => Decision::AskUser,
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
    let verified = kind.is_some_and(|kind| verified(snapshot, kind, locations, raw_input));
    decide(mode, kind, verified)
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

/// The `raw_input` keys a kind may carry and still be allowed unasked: each names a path, a
/// glob relative to one, or neither. They are the keys of the tools that the pinned adapters
/// send as those kinds with their input. Only claude-agent-acp 0.110.0 does: its `rawInput`
/// is the Claude SDK's tool input (`src/tool-calls/renderer.ts` `permissionToolCall`), typed
/// in `@anthropic-ai/claude-agent-sdk` 0.3.330 `sdk-tools.d.ts`. codex-acp 2.12.0 sends a
/// command's `{command, cwd}` (`CommandReporter.permission`) and no input for a file change
/// (`FileChangeReporter.permission`); gemini-cli 0.71.1 sends no `rawInput` at all
/// (`packages/cli/src/acp/acpSession.ts`). Theirs always ask.
struct Schema {
    /// The keys that name the call's target; one must be there unless `from_cwd`.
    paths: &'static [&'static str],
    /// Whether a call naming none of `paths` runs from the agent's working folder, which is
    /// the snapshot: `AgentRun::start` opens the session on `PathList::new(&[snapshot])`,
    /// which agent_servers sends as `session/new`'s `cwd`, and each app's project has the
    /// snapshot as its only worktree, which agent_servers starts the process in. Relative
    /// paths are taken from the snapshot on the same ground.
    from_cwd: bool,
    /// Keys the call must carry, besides its target.
    needs: &'static [&'static str],
    globs: &'static [&'static str],
    other: &'static [&'static str],
}

impl Schema {
    fn of(kind: ToolKind) -> Option<Self> {
        match kind {
            // `Read` (FileReadInput).
            ToolKind::Read => Some(Self {
                paths: &["file_path"],
                from_cwd: false,
                needs: &[],
                globs: &[],
                other: &["offset", "limit", "pages", "allow_large"],
            }),
            // `Glob` (GlobInput) and `Grep` (GrepInput; `file_path` as Grep's path is read by
            // `src/tool-calls/reporters/search.ts`). Both search their `path`, else the
            // working folder, and both require a `pattern`.
            ToolKind::Search => Some(Self {
                paths: &["path", "file_path"],
                from_cwd: true,
                needs: &["pattern"],
                globs: &["pattern", "glob"],
                other: &[
                    "output_mode",
                    "-B",
                    "-A",
                    "-C",
                    "context",
                    "-n",
                    "-i",
                    "-o",
                    "type",
                    "head_limit",
                    "offset",
                    "multiline",
                ],
            }),
            // `Edit` (FileEditInput) and `Write` (FileWriteInput).
            ToolKind::Edit => Some(Self {
                paths: &["file_path"],
                from_cwd: false,
                needs: &[],
                globs: &[],
                other: &["old_string", "new_string", "replace_all", "content"],
            }),
            _ => None,
        }
    }
}

/// Whether a glob can only match below the folder it is searched from: every character one
/// of `A-Z a-z 0-9 _ . * ? / -` and space, no `..` anywhere, and no word (split at a space,
/// as a tool may split it) that starts with `/`. Braces, classes and escapes are left out,
/// since a glob engine expands them (`{..,x}`, `\.\.`).
fn plain_glob(glob: &str) -> bool {
    glob.chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.*?/- ".contains(c))
        && !glob.contains("..")
        && !glob.split(' ').any(|word| word.starts_with('/'))
}

/// The most paths one tool call's input may name and still be judged.
pub const MAX_INPUT_PATHS: usize = 256;

/// Whether a tool call may run unasked as far as its targets go: its kind has a [`Schema`],
/// its `raw_input` is an object with only that schema's keys and with every key it needs, a
/// path key is there or the kind runs from the snapshot (`from_cwd`), every path key holds a
/// string (not starting with `~`; with the locations, fewer than [`MAX_INPUT_PATHS`]), every
/// glob key a [`plain_glob`] (Grep's regex `pattern` too), and those paths and every ACP
/// location lie inside `snapshot`. Locations only back the input up: they never stand in for
/// a target the input leaves out.
pub fn verified(
    snapshot: &Path,
    kind: ToolKind,
    locations: &[PathBuf],
    raw_input: Option<&serde_json::Value>,
) -> bool {
    use serde_json::Value;
    let (Some(schema), Some(Value::Object(fields))) = (Schema::of(kind), raw_input) else {
        return false;
    };
    let mut paths = locations.to_vec();
    let mut named = false;
    for (key, value) in fields {
        let key = key.as_str();
        if schema.paths.contains(&key) {
            let Value::String(path) = value else {
                return false;
            };
            if path.starts_with('~') || paths.len() >= MAX_INPUT_PATHS {
                return false;
            }
            paths.push(PathBuf::from(path));
            named = true;
        } else if schema.globs.contains(&key) {
            let Value::String(glob) = value else {
                return false;
            };
            if !plain_glob(glob) {
                return false;
            }
        } else if !schema.other.contains(&key) {
            return false;
        }
    }
    if !schema.needs.iter().all(|key| fields.contains_key(*key)) {
        return false;
    }
    if !named {
        if !schema.from_cwd {
            return false;
        }
        paths.push(snapshot.to_path_buf());
    }
    inside(snapshot, &paths)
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
