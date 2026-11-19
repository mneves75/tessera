# M9 plan: macOS integrations and AI agent mode

Written by the M9 executor on 2026-11-19 from the main session's decisions (2026-11-18), recorded
in [ADR 0021](../../adr/0021-agent-cli-and-agent-mode.md). Roots: **N** = Notepad++ v8.9.9
`PowerEditor/src/`, **P** = pi 1.5.2 (`@earendil-works/pi-coding-agent`).

## Objective and acceptance

Roadmap row M9: per-feature checks, and the agent mode's negative control. Done when each ticket
below is landed or deferred with its reason, chapter 12 says what landed, command coverage is
regenerated and `./init.sh` is green.

## Tickets, in build order

| # | Ticket | Seam (where the test bites) | Check |
|---|---|---|---|
| 1 | Agent CLI `tessera-cli`: argument parsing (Notepad++ flags `-n -c -l -multiInst -nosession -ro`, N `winmain.cpp:340–345, 722–760`), wire protocol, socket in the per-user temp folder at 0600, `getpeereid` owner check both ways, start the app when it is not running | new pure crate `crates/tessera_cli` (no Zed): `parse`, `Request`/`Reply`, `serve`/`call` over a real socket in a temp folder | unit tests; a socket round trip; a foreign mode or a wrong peer refused |
| 2 | App side of the CLI: `open`, `list`, `goto`, `run`, `text` (read-only), `wait` | `crates/tessera/src/cli_server.rs`, handler tested on a GPUI test app with real documents | open with `-n`/`-c` puts the caret there; `-ro` opens read-only; `text` returns the buffer, not the disk; `wait` returns only after the tab closes |
| 3 | AI agent mode: per-request toggle, scope line, four Tessera tools through a shipped pi extension that forwards each call to Tessera as an `extension_ui_request` (`input`), host policy in Tessera | `crates/pi_rpc` (agent flags, `ToolCall` event, `answer`), `crates/tessera/src/agent.rs` (pure policy over a document list), AI panel wiring | negative control: closed document or path refused; edit outside the proposal refused; mode off refuses every call; a built-in tool name refused; agent flags disable built-ins |
| 4 | App Intents target | build.sh | deferred if it cannot be built and signed without an Xcode project (decision) |
| 5 | Quick Look preview extension | build.sh | same |
| 6 | Spotlight preference, off by default, paths and names only | `crates/tessera/src/spotlight.rs` | off donates nothing; on, the item carries name and path, never contents |

## Seams

- The CLI's logic is a pure crate so it is tested without GPUI and the binary stays small.
- The app handles each request on the main thread through one function,
  `cli_server::handle(request, cx)`, so tests drive it without a socket.
- Agent mode's policy (`agent::Policy`) is a pure function from (mode, open documents, call) to a
  reply or a refusal; the panel only routes calls to it. Proposals apply through
  `Documents::apply_view_edits` against the snapshot they were proposed on, so any change since
  refuses them.

## Red-team

- **A spoofed server or client on the socket.** Both ends check `getpeereid` against the
  effective uid; the socket is created at 0600 in a folder only the user can enter
  (`confstr(_CS_DARWIN_USER_TEMP_DIR)`); a stale socket file is replaced only when no app answers.
- **`text` as an exfiltration path.** It reads only documents already open, never the disk, and
  only for the same user. Read-only by construction: no reply carries a write.
- **`run` running anything.** Only `IDM_*` commands in the menu table, through the same funnel as
  the menu (CMD-FUNNEL-1); an unknown or disabled id is refused.
- **Prompt injection in agent mode** (OWASP LLM01, LLM06). Tools can only read documents the user
  has open and propose edits the user applies; no file system, shell or network tool exists. pi's
  built-ins are off by flag and by allowlist, and Tessera refuses and stops on any tool it did not
  define.
- **A user extension posing as a Tessera tool.** It reaches the same host policy: it gets nothing a
  model would not.
- **Proposal applied to a changed document.** `apply_view_edits` refuses a stale snapshot.
- **Two pi children.** Switching mode restarts pi with the other flag set; the child never keeps
  agent flags while the mode is off.
- **App Intents and Quick Look faked.** Not shipped unless they build, sign and register.
</content>
</invoke>

## Outcome (2026-11-19)

Tickets 1–3 landed (chapter 12: MAC-CLI-1, MAC-AGENT-1). Tickets 4–6 are deferred with their
reasons in MAC-INT-2, MAC-QL-1 and MAC-SPOT-1. A live check on a throwaway bundle drove the CLI
end to end and found the CLI starting the app on any connect error, now fixed and tested.
