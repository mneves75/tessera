# The AI panel's request across backends: `AiPanel.tla`

## Promise

The panel runs one request at a time, for pi or for an ACP agent. Whatever works for the user shows
Stop. Stop ends the request it is pressed for: a stopped agent never starts and never goes on. Only
pi's own request is under Stop's three-second deadline.

[pi-rpc](../pi-rpc/README.md) models pi's side of a request in detail. This model covers what that
one leaves out: the pi child stays alive between requests, beside an agent's request.

## Implementation map

| Variable | [`ai_panel.rs`](../../../crates/tessera/src/ai_panel.rs) |
| --- | --- |
| `backend` | `AiPanel::backend`, changed by the Agent button, which stops the request first |
| `pi` | `AiPanel::client`: no child, or one that is idle or has a prompt |
| `start`, `agent`, `running`, `timer` | `AiPanel::request`: `Starting`, `Acp`, not `Idle`, and `Pi { stopping }` |
| `stopped` | Ghost: the user stopped an ACP request and has sent nothing since |

## Run

```sh
docs/formal/check.sh docs/formal/ai-panel
```

| Config | Purpose | Exit | Violated |
| --- | --- | --- | --- |
| `AiPanel.cfg` | One `Request` value, and Stop acts on it | 0 | |
| `ShippedStop.cfg` | Beta 11: `running`, `starting`, `acp_session`, `client` and `stopping` as separate fields | 12 | `StopIsFinal` |
| `ShippedHidden.cfg` | The same | 12 | `WorkShowsStop` |
| `ShippedDeadline.cfg` | The same | 12 | `DeadlineIsPis` |

`ShippedStop` counterexample: ask pi, switch to Codex, let pi settle, ask Codex, press Stop while it
starts. Beta 11's `stop` found the idle pi first, sent the abort there and left the start running.
Three seconds later the panel said that pi had not stopped, and Codex worked on with no Stop button.

## Tests

`stop_ends_an_agents_start_beside_an_idle_pi` and `an_idle_pi_does_not_end_an_agents_request` in
`ai_panel.rs` replay the counterexamples on the real panel.

## Not modeled

Request contents, the agent's sandbox and files, the login shell's time limit, and process exit
timing. `RunFiles` ties the run's temp folder and home lock to the request value that holds them.
