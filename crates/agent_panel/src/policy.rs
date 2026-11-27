//! Permission decisions for agent tool calls (KTD6).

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

/// Decides a permission request. Reads are allowed because the OS sandbox already
/// confines them to the snapshot; a missing kind is treated as unknown and asks.
pub fn decide(mode: Mode, kind: Option<ToolKind>) -> Decision {
    match kind {
        Some(ToolKind::Read | ToolKind::Search | ToolKind::Think) => Decision::Allow,
        Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) => match mode {
            Mode::Perguntar => Decision::Deny,
            Mode::Editar => Decision::Allow,
        },
        // The agent must not leave the mode the user picked.
        Some(ToolKind::SwitchMode) => Decision::Deny,
        Some(ToolKind::Execute | ToolKind::Fetch | ToolKind::Other) | None => Decision::AskUser,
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
