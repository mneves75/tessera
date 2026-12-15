//! A run: one sandboxed ACP session on a snapshot, with the KTD6 policy answering every
//! permission request the agent sends. Requests the policy leaves to the user wait in
//! [`AgentRun::asking`] until [`AgentRun::answer`]. Dropping the run drops the
//! connection, which kills the agent.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use acp_thread::{
    AcpThread, AcpThreadEvent, AgentConnection, AuthRequired, AuthorizationKind, LoadError,
    PermissionOptions, PermissionRequestId, SelectedPermissionOutcome,
};
use agent_client_protocol::v2::schema as acp;
use agent_servers::AcpConnection;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FutureExt as _, Subscription, Task,
    WeakEntity,
};
use project::agent_server_store::{AgentServerCommand, AgentServerStore};
use project::{AgentId as ServerId, Project};
use util::path_list::PathList;

use crate::policy::{self, Decision, Mode, OptionKind, PermOption, ToolKind};
use crate::sandbox::{SandboxSpec, wrap};

/// Why a run could not start, each with its own message in the panel.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("o agente não está instalado: {0}")]
    AgentMissing(PathBuf),
    #[error("o agente pede login{}", .0.as_deref().map(|d| format!(": {d}")).unwrap_or_default())]
    NotLoggedIn(Option<String>),
    #[error("o agente saiu antes de responder: {0}")]
    Exited(String),
    #[error("o agente não respondeu em {} s", .0.as_secs())]
    NoResponse(Duration),
    #[error("o sandbox recusou a execução: {0}")]
    Sandbox(#[from] crate::sandbox::SandboxError),
    #[error("{0:#}")]
    Other(anyhow::Error),
}

impl RunError {
    fn classify(error: anyhow::Error) -> Self {
        if let Some(auth) = AuthRequired::from_error(&error) {
            return Self::NotLoggedIn(auth.description.clone());
        }
        match error.downcast_ref::<LoadError>() {
            Some(LoadError::Exited { status, stderr }) => Self::Exited(match stderr {
                Some(stderr) => format!("{status}: {stderr}"),
                None => status.to_string(),
            }),
            // Death after `initialize` (while the session opens) reaches the start only as a
            // closed transport; the process watcher reports to sessions, and there is none yet.
            _ if error
                .downcast_ref::<agent_client_protocol::Error>()
                .is_some_and(|e| {
                    agent_client_protocol::is_incoming_transport_closed(e)
                        || agent_client_protocol::is_connection_terminated(e)
                }) =>
            {
                Self::Exited("a conexão fechou ao abrir a sessão".to_owned())
            }
            _ => Self::Other(error),
        }
    }
}

/// What the panel shows changing; the thread's own events carry the entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvent {
    /// A request now waits for the user.
    Asking(PermissionRequestId),
    /// The policy answered a request without the user.
    Decided(PermissionRequestId, Decision),
    /// A turn ended or failed; the changeset may have changed.
    TurnEnded,
}

pub struct AgentRun {
    thread: Entity<AcpThread>,
    mode: Mode,
    /// The folder the agent works in.
    snapshot: PathBuf,
    asking: Vec<PermissionRequestId>,
    _events: Subscription,
}

impl EventEmitter<RunEvent> for AgentRun {}

/// Wraps `agent` in the sandbox `spec` with the environment `env`. The agent binary is
/// checked first so a missing install gets its own message rather than a sandbox exit.
pub fn sandboxed_command(
    spec: &SandboxSpec,
    env: &[(OsString, OsString)],
    agent: &Path,
    args: &[OsString],
) -> Result<AgentServerCommand, RunError> {
    if !agent.is_file() {
        return Err(RunError::AgentMissing(agent.to_path_buf()));
    }
    let (path, argv) = wrap(spec, env, agent, args)?;
    let args = argv
        .into_iter()
        .map(|a| {
            a.into_string()
                .map_err(|a| RunError::Other(anyhow::anyhow!("argumento não UTF-8: {a:?}")))
        })
        .collect::<Result<_, _>>()?;
    // The wrapper's own env (`env -i` plus the allowlist) is the agent's whole
    // environment; nothing is added on top.
    Ok(AgentServerCommand {
        path,
        args,
        env: None,
    })
}

/// How long an agent may take to start and open its session. An agent that sends a frame
/// JSON-RPC cannot parse, or never answers, would otherwise leave the start pending forever.
pub const START_DEADLINE: Duration = Duration::from_secs(120);

impl AgentRun {
    /// Starts the agent over protocol v1 (never v2, see `NO_PROTOCOL_V2`) and opens a
    /// session on `snapshot`. `resume` loads an earlier session when the agent can. Past
    /// `deadline` the start fails with [`RunError::NoResponse`]; dropping the task, or the
    /// deadline passing, drops the connection, which kills the agent.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        agent: ServerId,
        command: AgentServerCommand,
        project: Entity<Project>,
        store: WeakEntity<AgentServerStore>,
        snapshot: PathBuf,
        mode: Mode,
        default_mode: Option<acp::SessionConfigValueId>,
        resume: Option<acp::SessionId>,
        deadline: Duration,
        cx: &mut App,
    ) -> Task<Result<Entity<AgentRun>, RunError>> {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            let start = async {
                let connection: Rc<dyn AgentConnection> = Rc::new(
                    AcpConnection::stdio(
                        agent,
                        project.clone(),
                        project::agent_server_store::ResolvedAgentServerCommand::without_installation_lease(command),
                        store,
                        default_mode,
                        Default::default(),
                        cx,
                    )
                    .await
                    .map_err(RunError::classify)?,
                );
                let dirs = PathList::new(&[snapshot.as_path()]);
                let thread = cx
                    .update(|cx| match resume {
                        Some(id) if connection.supports_load_session() => {
                            connection.clone().load_session(id, project, dirs, None, cx)
                        }
                        _ => connection.clone().new_session(project, dirs, cx),
                    })
                    .await
                    .map_err(RunError::classify)?;
                Ok::<_, RunError>(thread)
            };
            let thread = start
                .with_timeout(deadline, &executor)
                .await
                .map_err(|_| RunError::NoResponse(deadline))??;
            Ok(cx.new(|cx| Self::new(thread, mode, snapshot, cx)))
        })
    }

    fn new(
        thread: Entity<AcpThread>,
        mode: Mode,
        snapshot: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = cx.subscribe(&thread, |this, thread, event, cx| {
            match event {
                AcpThreadEvent::ToolAuthorizationRequested(id) => this.decide(*id, cx),
                // The panel has no form for an elicitation: it is refused, so the turn goes on.
                AcpThreadEvent::ElicitationRequested(id) => {
                    let id = id.clone();
                    thread.update(cx, |thread, cx| thread.cancel_elicitation(&id, cx));
                }
                AcpThreadEvent::Stopped { .. }
                | AcpThreadEvent::Error
                | AcpThreadEvent::ConnectionLost => cx.emit(RunEvent::TurnEnded),
                _ => {}
            }
            // Only requests the thread still holds wait: one answered, replaced or dropped
            // leaves, and one that outlives its turn stays answerable.
            this.prune(cx);
        });
        let mut this = Self {
            thread: thread.clone(),
            mode,
            snapshot,
            asking: Vec::new(),
            _events: events,
        };
        // Requests that arrived before the subscription.
        let pending: Vec<_> = thread
            .read(cx)
            .pending_permission_requests()
            .map(|r| r.id)
            .collect();
        for id in pending {
            this.decide(id, cx);
        }
        this
    }

    /// The snapshot the run's agent works in.
    pub fn snapshot(&self) -> &std::path::Path {
        &self.snapshot
    }

    pub fn thread(&self) -> &Entity<AcpThread> {
        &self.thread
    }

    /// Concatenated assistant message text produced by the thread so far (excludes thoughts).
    pub fn assistant_text(&self, cx: &App) -> String {
        let mut out = String::new();
        for entry in self.thread.read(cx).entries() {
            let acp_thread::AgentThreadEntry::AssistantMessage(message) = entry else {
                continue;
            };
            for chunk in &message.chunks {
                let acp_thread::AssistantMessageChunk::Message { block, .. } = chunk else {
                    continue;
                };
                for part in block.source_blocks() {
                    if let acp::ContentBlock::Text(content) = part {
                        out.push_str(&content.text);
                    }
                }
            }
        }
        out
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Requests waiting for the user, oldest first.
    pub fn asking(&self) -> &[PermissionRequestId] {
        &self.asking
    }

    pub fn send(&mut self, text: &str, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        let send = self
            .thread
            .update(cx, |thread, cx| thread.send(vec![text.into()], cx));
        cx.background_spawn(async move { send.await.map(|_| ()) })
    }

    /// How long [`AgentRun::cancel`] waits for the agent to stop.
    pub const CANCEL_DEADLINE: Duration = Duration::from_secs(5);

    /// `session/cancel`: the turn stops, and the thread refuses every waiting request. An
    /// agent that ignores it past [`AgentRun::CANCEL_DEADLINE`] fails the task; dropping the
    /// run then kills it.
    pub fn cancel(&mut self, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        let cancel = self.thread.update(cx, |thread, cx| thread.cancel(cx));
        self.prune(cx);
        let executor = cx.background_executor().clone();
        cx.background_spawn(async move {
            cancel
                .with_timeout(Self::CANCEL_DEADLINE, &executor)
                .await
                .map_err(|_| anyhow::anyhow!("o agente não parou"))?
        })
    }

    fn prune(&mut self, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx);
        let before = self.asking.len();
        self.asking
            .retain(|id| thread.permission_request(*id).is_some());
        if self.asking.len() != before {
            cx.notify();
        }
    }

    /// The user's answer to a waiting request: "Permitir uma vez" or "Negar".
    pub fn answer(&mut self, id: PermissionRequestId, allow: bool, cx: &mut Context<Self>) {
        let Some(at) = self.asking.iter().position(|a| *a == id) else {
            return;
        };
        self.asking.remove(at);
        // Carried out for the call as it is now: an agent can update a call while it waits,
        // and one it turned into a call the mode refuses is refused, though allowed.
        let decision = if allow && self.judge(id, cx) != Some(Decision::Deny) {
            Decision::Allow
        } else {
            Decision::Deny
        };
        self.carry_out(id, decision, cx);
    }

    fn decide(&mut self, id: PermissionRequestId, cx: &mut Context<Self>) {
        if self.asking.contains(&id) {
            return;
        }
        let Some(decision) = self.judge(id, cx) else {
            return;
        };
        if decision == Decision::AskUser {
            self.asking.push(id);
            cx.emit(RunEvent::Asking(id));
            cx.notify();
            return;
        }
        self.carry_out(id, decision, cx);
        cx.emit(RunEvent::Decided(id, decision));
    }

    /// The policy's decision on a request's tool call as the thread holds it now; `None`
    /// once the thread no longer holds the request.
    fn judge(&self, id: PermissionRequestId, cx: &App) -> Option<Decision> {
        let thread = self.thread.read(cx);
        let request = thread.permission_request(id)?;
        // An action choice runs the tool whatever is picked, and a generic request has no
        // tool call to judge: neither is answered, both are cancelled.
        // Options that share an id are malformed: the reply names one id, so the agent, not
        // the choice, would decide what it means. Refused like a generic request.
        let decision = match (request.legacy_kind(), request.legacy_tool_call_id()) {
            (Some(AuthorizationKind::PermissionGrant), Some(call))
                if !request
                    .legacy_options()
                    .is_some_and(|o| perm_options(o).is_none()) =>
            {
                policy::decide(
                    self.mode,
                    thread
                        .tool_call(call)
                        .and_then(|(_, call)| tool_kind(call.kind())),
                )
            }
            _ => Decision::Deny,
        };
        Some(decision)
    }

    fn carry_out(&mut self, id: PermissionRequestId, decision: Decision, cx: &mut Context<Self>) {
        let allow = decision == Decision::Allow;
        self.thread.update(cx, |thread, cx| {
            let chosen = thread
                .permission_request(id)
                .filter(|r| r.legacy_kind() == Some(AuthorizationKind::PermissionGrant))
                .and_then(|r| r.legacy_options())
                .and_then(|options| {
                    let offered = perm_options(options)?;
                    let pick = policy::pick_option(&offered, allow)?.to_owned();
                    let kind = offered.iter().find(|o| o.id == pick)?.kind;
                    Some((pick, kind))
                });
            match chosen {
                Some((option, kind)) => thread.authorize_permission_request(
                    id,
                    SelectedPermissionOutcome::new(option.into(), acp_kind(kind)),
                    cx,
                ),
                // No option fits the decision, or the options are malformed: cancelling
                // refuses the call.
                None => thread.cancel_permission_request(id, cx),
            }
        });
        cx.notify();
    }
}

/// ACP's kind as ours. A kind ACP adds later is unknown, and unknown asks the user.
fn tool_kind(kind: &acp::ToolKind) -> Option<ToolKind> {
    Some(match kind {
        acp::ToolKind::Read => ToolKind::Read,
        acp::ToolKind::Edit => ToolKind::Edit,
        acp::ToolKind::Delete => ToolKind::Delete,
        acp::ToolKind::Move => ToolKind::Move,
        acp::ToolKind::Search => ToolKind::Search,
        acp::ToolKind::Execute => ToolKind::Execute,
        acp::ToolKind::Think => ToolKind::Think,
        acp::ToolKind::Fetch => ToolKind::Fetch,
        acp::ToolKind::SwitchMode => ToolKind::SwitchMode,
        acp::ToolKind::Other => ToolKind::Other,
        _ => return None,
    })
}

/// The options we can choose among, those of a kind we know; `None` when any two options on
/// the wire, of whatever kind, share an id, since a reply naming that id is ambiguous.
fn perm_options(options: &PermissionOptions) -> Option<Vec<PermOption>> {
    let wire: Vec<&acp::PermissionOption> = match options {
        PermissionOptions::Flat(options) => options.iter().collect(),
        PermissionOptions::Dropdown(choices)
        | PermissionOptions::DropdownWithPatterns { choices, .. } => {
            choices.iter().flat_map(|c| [&c.allow, &c.deny]).collect()
        }
    };
    let mut ids = std::collections::HashSet::new();
    if !wire.iter().all(|o| ids.insert(&o.option_id)) {
        return None;
    }
    let offered = wire
        .into_iter()
        .filter_map(|o| {
            let kind = match o.kind {
                acp::PermissionOptionKind::AllowOnce => OptionKind::AllowOnce,
                acp::PermissionOptionKind::AllowAlways => OptionKind::AllowAlways,
                acp::PermissionOptionKind::RejectOnce => OptionKind::RejectOnce,
                acp::PermissionOptionKind::RejectAlways => OptionKind::RejectAlways,
                _ => return None,
            };
            Some(PermOption {
                id: o.option_id.to_string(),
                kind,
            })
        })
        .collect();
    Some(offered)
}

fn acp_kind(kind: OptionKind) -> acp::PermissionOptionKind {
    match kind {
        OptionKind::AllowOnce => acp::PermissionOptionKind::AllowOnce,
        OptionKind::AllowAlways => acp::PermissionOptionKind::AllowAlways,
        OptionKind::RejectOnce => acp::PermissionOptionKind::RejectOnce,
        OptionKind::RejectAlways => acp::PermissionOptionKind::RejectAlways,
    }
}
