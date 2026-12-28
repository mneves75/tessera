# ADR 0022 — External Agents over ACP in an OS Sandbox

Status: accepted, 2026-11-28 (supersedes the "Zed's agent panel with ACP" Rejected entries in [ADR 0012](0012-pi-over-rpc.md#rejected) and [ADR 0021](0021-agent-cli-and-agent-mode.md#rejected)).

## Decision

Both Agents Notes (`crates/agentnotes`) and Tessera (`crates/tessera`) run external coding agents over the Agent Client Protocol (ACP) through Zed's lower ACP crates (`agent_servers`, `acp_thread`, `action_log`) wrapped under our own UI crate (`crates/agent_panel`) and snapshot engine (`crates/run_workspace`).

- **No Zed cloud agent stack.** `agent_ui`, `agent` and `language_models` stay out of the dependency graph. Every cloud crate `agent_servers` references (`client`, `cloud_api_client`, `cloud_llm_client`, `language_model`) is one Tessera already links and keeps inert behind `BlockedHttpClient`.
- **Two-layer containment (KTD6).**
  1. **OS sandbox:** every agent process launches inside `sandbox-exec` on macOS or `bwrap --unshare-all --share-net --die-with-parent --new-session` on Linux, where a Landlock scope also refuses the host's abstract Unix sockets (Linux 6.12 or later with Landlock turned on; `bwrap` must then work without setuid). Its run snapshot (`<data>/runs/<id>/snapshot/`) is the only user data it can read (read-only in Perguntar, read-write in Editar). Its config folder is an app-owned private home (`AgentHome`), wiped to persisted login/transcripts before every run and read-only at its top with `DENY_WRITES` blocking hooks, settings, plugins and MCP configs.
  2. **Permission policy & client refusals:** vendored `agent_servers` (patch 11) advertises `terminal(false)`, no client `fs/*` and no `terminal-auth`, and refuses `terminal/create`, `fs/read_text_file` and `fs/write_text_file` unconditionally so symlink planting cannot reach the host process. Every permission request an agent sends asks the user: there is no auto-approval and no "always", a mode switch and any change in Perguntar are refused, and "Permitir uma vez" answers only while the call's locations (path and line) and raw input are unchanged since they were drawn.
- **Scoped installs (KTD7) and allowlisted environment (KTD8).** Agent downloads run only on explicit user action through `ScopedHttpClient` limited to the ACP registry CDN and the chosen entry's pinned hosts, using the login shell's `NodeRuntime` without downloading Node. Agent processes inherit only an allowlist of locale/PATH/proxy/CA variables from the login shell, never exported tokens.
- **Snapshot-then-apply (KTD5).**
  - **Agents Notes** snapshots the chosen vault scope (excluding hidden entries, `Trash/`, symlinks and `.agentnotes/agent-exclude.json`), diffs against baseline hashes, flags URL/HTML additions for mandatory inspection, and applies through `safe_save` with conflict copies (`X (agente).md`) and single-step undo.
  - **Tessera** snapshots the open documents in scope (including untitled buffers under `untitled/`, never real paths), converts each changed file into a single minimal prefix/suffix range `agent::Proposal`, and applies it through Tessera's existing `agent::apply` gate (`crates/tessera/src/agent.rs:191-215`), refusing any document that was closed, changed or marked read-only since the snapshot (AE6).
- **Gemini credentials lookup.** `agent_servers` queries Zed's credentials provider (`custom.rs:298`, the keychain path covered by ADR 0019). Tessera and Agents Notes store no model keys there; the lookup finds nothing and writes nothing.
- **macOS Keychain & Claude withholding.** Because reading `~/Library/Keychains` inside Seatbelt lets `/usr/bin/security` reach every item trusting that tool, `sandbox.rs` no longer grants Keychain reads and macOS builds withhold Claude until a login outside the Keychain is chosen (`07bdd054`, `d43a949b`).
- **`pi_rpc` retention (R10 / U10).** `pi-acp` is parked under KTD6 because pi has no built-in permission gate for shell commands. Tessera therefore keeps `pi (pi_rpc)` available beside ACP agents in the AI panel until `pi-acp` passes the canary gate with command confirmation.

## Why this supersedes ADR 0012 / ADR 0021 Rejected

ADR 0012 (`:109-111`) and ADR 0021 (`:193`) rejected Zed's full `agent_ui` panel because it pulls in cloud language models and account UI. Using only Zed's lower ACP crates keeps the app local-only and adds OS-level read confinement that in-process extensions cannot guarantee.

## Side effects added to ADR 0011

- User-initiated agent installs (`ScopedHttpClient`, pinned npm `--save-exact` or checksummed archive under `<data>/agents/`).
- User-initiated agent sign-in (runs the fixed `AgentConfig::login` command on the private `AgentHome`).
- Sandboxed ACP agent child processes (`sandbox-exec` on macOS, `bwrap` on Linux) and their per-run snapshot/temp directories under `<data>/runs/<id>/`.

## Residual risks

- **Network egress:** the OS sandbox permits outbound network access so the agent can reach its model API; a prompt-injected agent can exfiltrate bytes from its snapshot. Closing this requires an egress allowlist broker (out of scope for v1).
- **Same-user processes (O1):** as in ADR 0012/0021, another process running as the same OS user is outside the sandbox boundary.
