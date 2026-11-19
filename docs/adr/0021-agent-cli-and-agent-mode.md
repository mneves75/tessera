# ADR 0021 — Agent CLI over a user socket, and an opt-in AI agent mode with Tessera-defined tools

Status: accepted, 2026-11-18 (main session decisions for M9; recorded 2026-11-19). Numbered 0021
because 0020 is reserved for M8's plugin ADR, which runs in parallel from the same base.

## Decisions

### Agent CLI

- A small binary in the bundle, `Contents/MacOS/tessera-cli` (crate `tessera_cli`, no Zed). The
  user may install a `tessera` symlink to it; Tessera never installs it system-wide.
- It talks to the running app over a Unix socket, `tessera-cli.sock` in the per-user temp folder
  (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, a folder only the user can enter). The socket is 0600, and
  both ends check the peer's uid with `getpeereid(2)` against their own effective uid.
  `TESSERA_CLI_SOCKET` names another path (tests use a temporary folder).
- Commands: `open <files> [-n line] [-c col]`, `list`, `goto <line> [col]`, `run <IDM_* name or
  id>`, `text <file>` (an open document's text, read-only), `wait <files>` (opens them and returns
  when each is closed, so `EDITOR="tessera wait"` works).
- Bare file arguments take Notepad++'s own flags where they map (`winmain.cpp:340–345,
  722–760`): `-nLINE`, `-cCOL`, `-lLANG`, `-multiInst` (a new window), `-nosession` (accepted;
  Tessera restores no session), `-ro`.
- If no app answers, the CLI starts the app beside it (`tessera` in the same folder, or
  `TESSERA_APP`) and waits for the socket.

Chosen over AppleScript (needs an sdef and the Automation permission prompt) and XPC (needs a
launchd service and entitlements): a socket is scriptable from any shell and any agent and needs no
entitlement.

### AI agent mode

- Off by default; a per-request toggle in the AI panel. While on, the panel shows "can read and
  edit: <open documents>".
- pi gets only four tools, all defined by Tessera: `tessera_list_open_documents`,
  `tessera_read_document` (bounded), `tessera_propose_edit` (a proposal the user applies or
  rejects; Apply is one undo step through `Documents::apply_view_edits`) and `tessera_find`
  (read-only; literal text on this branch, `npp_regex` once M3's engine is merged). They carry a `tessera_` prefix because pi has a built-in
  `find` tool, and an allowlist naming `find` could enable it.
- The tools live in a pi extension Tessera ships (`crates/tessera/assets/pi/tessera-tools.js`),
  loaded with `-e`. Each tool's `execute` forwards the call to Tessera as an
  `extension_ui_request` of method `input` (P `docs/rpc-extension-ui.md`), the existing RPC
  channel, and returns Tessera's answer. The extension holds no logic: Tessera's `agent::Policy`
  decides every call.
- Agent mode's pi child gets, instead of `--no-tools`: `--no-builtin-tools` ("Disable built-in
  tools by default but keep extension/custom tools enabled") and `--tools <the four names>` (an
  allowlist; P `pi --help`, 1.5.2), plus every other ADR 0012 flag (`--no-mcp` included). Switching
  the mode restarts pi with the other flag set.
- Refused by Tessera, whatever pi does: any call while the mode is off; a document that is not
  open, or a path; an edit whose text is not found exactly once, and applying a proposal to a
  document changed since; any tool name Tessera did not define (the request is stopped).

## Spotlight

None by default: opening a file donates nothing. A Tessera-only setting, "Index recent files in
Spotlight" (`UserDefaults` key `TesseraIndexRecentFilesInSpotlight`, MAC-PREF-1), off by default;
when on, it indexes only the path and name of a file the user opened, never its contents. A privacy
decision: document text never leaves the app's own state through the system index.

## Deferred

App Intents (MAC-INT-2), Quick Look (MAC-QL-1) and the Spotlight preference (MAC-SPOT-1); chapter 12 gives each reason.

## Rejected

- **Tools in pi with Tessera's checks inside the extension.** The model's side would hold the
  policy; a second extension could change it. The host decides.
- **Agent mode through Zed's agent panel and ACP** (ADR 0012, Rejected): it brings Zed's agent stack.
</content>
</invoke>
<invoke name="Bash">
<parameter name="command">cd /Users/mneves/dev/PROJETOS/notepad++_macos/.scratch/wt-m9 && git add docs/specs/m9-macos/plan.md docs/adr/0021-agent-cli-and-agent-mode.md && git commit -q -m "docs(m9): plan with tickets, seams and red-team; ADR 0021 for the agent CLI and agent mode" && git log --oneline -1; sed -n 1,60p Cargo.toml | rg -n 'members|crates/|libc|serde|tempfile|thiserror'