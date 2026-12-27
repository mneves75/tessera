# ADR 0012 — AI calls go to pi over its RPC mode, with tools off

Status: accepted, 2026-11-15 (owner's goal: "integrated with https://pi.dev/ to allow AI calls
within the app").

## Decision

Tessera talks to pi (pi.dev, `@earendil-works/pi-coding-agent`, 1.5.2 at this date) by starting
`pi --mode rpc` as a child process and exchanging JSONL records on its stdin and stdout, as pi's
`docs/rpc.md` specifies. Each window's AI panel has one child. It starts on the first AI request,
not at launch, and stops when the app quits: stdin closed, SIGTERM after 50 ms, SIGKILL after
another 50, all inside the 200 ms GPUI gives quit handlers. Records go to pi's stdin through a writer thread, so sending a whole
document never blocks the window while pi is not reading yet.

pi is a Node program (`#!/usr/bin/env node`), and an app opened from Finder has launchd's bare
`PATH`, without the folders version managers (nvm, mise, asdf) put `node` in. So the first request
reads the login shell's `PATH` the way Zed does at its own start (the user's shell run with `-l -i`,
re-running the binary with `--printenv`, `util::shell_env::capture`), but only for pi's child:
Tessera's own environment stays as launched. pi gets that `PATH`, then the process's, then the
usual install folders (`~/.bun/bin`, `~/.local/bin`, `~/.npm-global/bin`, `~/.volta/bin`,
`/opt/homebrew/bin`, `/usr/local/bin`). The shell gets 10 s; past that, pi starts without it and
the shell is left to finish on its own. Stop during that wait ends the request before pi starts.
Once pi runs, Stop sends `abort`; a pi still running 3 s after the request's first Stop is shut
down and the request ends (`ai_panel::STOP_GRACE`); a later Stop keeps that deadline. A pi that can
no longer take a request is let go with its events, so its late exit cannot end the next request's
start (2026-11-29, audit 0.6.0 ticket 03; tests `stop_shuts_down_a_pi_that_does_not_settle`,
`a_second_stop_keeps_the_first_deadline`, `a_failed_pi_late_exit_leaves_the_next_start_alone`).
Started from a terminal, the process `PATH` already is the shell's and no shell runs.

The child always gets these flags:

| Flag | Why |
|---|---|
| `--no-tools` | no built-in or extension tool can read, write or run anything |
| `--no-mcp` | no MCP server connects and no MCP tool exists (`--no-tools` does not cover MCP) |
| `--no-skills`, `--no-prompt-templates` | nothing from the user's pi setup expands into the prompt |
| `--no-context-files` | no `AGENTS.md`/`CLAUDE.md` from the working folder enters the prompt |
| `--no-approve` | project-local `.pi/` resources are ignored |
| `--no-session` | pi stores nothing on disk for these calls |

Extensions stay loaded, so providers that come from extensions (this profile: `pi-claude-auth`)
remain usable. They are the user's own installed pi extensions, run as the user's pi runs them:
they see the prompt text, the document context included, and run with pi's permissions. Tools
stay off by flag, so the model can call nothing. This is the user's choice of pi setup, not an
escalation by Tessera (recorded 2026-11-19 after Codex's final M9 pass; ADR 0021 keeps agent
mode, where Tessera grants tools, to Tessera's extension alone). The provider and model are pi's own defaults (`defaultProvider`/`defaultModel` in
`~/.pi/agent/settings.json`) unless the user picks one; Tessera never stores credentials.

A request is sent only on an explicit user action. Its text is the user's instruction plus the
context the user chose (the selection, or the document when nothing is selected), with the file
name and language. Answers stream into the AI panel; applying one to the document is a separate,
undoable action. One answer holds at most `pi_rpc::MAX_RECORD` bytes (64 MiB), all its deltas
together: the largest document a request can carry, since pi echoes the whole prompt in one
record. The delta that would pass it stops the request, drops the whole answer (never a truncated
one) and the panel says why (Codex review 4, P2).

Dialog requests from extensions (`extension_ui_request` with `select`, `confirm`, `input`,
`editor`) are answered with a cancellation; fire-and-forget requests (`notify`, `setStatus`, …)
are shown in the panel's status line or ignored.

## Evidence (2026-11-15, this Mac)

- Known positive: `pi -p --no-session --no-context-files --thinking off "Reply with exactly the
  word: ok"` answered `ok` in 34 s (cold start with extensions; the reason the child is long-lived).
- Negative control over RPC, same prompt asking the model to run `echo TESSERA_PROBE_42` with its
  bash tool: default flags → 1 `tool_execution_start`, answer `TESSERA_PROBE_42`; the flags above →
  0 tool events, answer `NO_TOOLS`. Both runs emitted `extension_ui_request` records.

## Why

- pi's RPC mode is its documented, language-independent integration; the SDK is TypeScript
  in-process and would put a JavaScript runtime inside the app.
- pi's own security notes (`docs/security.md`) say tools run with the user's permissions and that
  file content can steer the model. An editor opens untrusted files by design, so tools stay off:
  OWASP's LLM Top 10 calls the two risks prompt injection (LLM01) and excessive agency (LLM06).
- `--no-session` keeps document text out of pi's session files; the provider still receives what
  the user sends, which the panel states before the first request.

## Residual risk: the agent extension is loaded by path (2026-11-20, final review 9)

Agent mode's pi loads Tessera's extension from a path (ADR 0021). On every start `pi_rpc`
writes it by descriptor into `<data>/pi/agent/extension/tessera-tools.js`, through the settings
door (`safe_save::settings::Root`, the one private writer). The agent folder's path holds no link
(`Root::open` refuses one anywhere on it, so a `TESSERA_DATA_DIR` reached through a link starts no
agent). The agent folder and the extension's folder are opened without following and made `0700`
with an empty ACL, a missing one made in a private room first. The old file is removed, and the
new one is staged in a private room at `0600` with an empty ACL before its first byte and renamed
in, so an inheritable ACL above never lets another user read it, even briefly (Codex review 4,
P1, T3). The folder must hold no link. Right before spawn each of
the three paths is checked again (`lstat`, no link, the identity setup made), and the `-e` path is
the one inside that folder. pi cannot take the extension any other way: stdin carries the RPC
records, `-e` takes a path or `builtin:<name>` (`cli/args.js:156`, 1.5.2), and its loader
`realpathSync`s the path before `jiti.import` (`core/extensions/loader.js:490`,
`utils/paths.js:13`), so a descriptor path such as `/dev/fd/N` is not a supported route.
What remains: a process of the same user that swaps the file, its folder or a folder above the
data folder after that last check and before pi reads the file runs its code in agent mode's pi.
Such a process already has the user's own file access, the threat model ADR 0021 accepts for the
CLI; the window is the time from the check to pi's read.

Recorded out of scope under the threat model's O1, a process running as the same user (review 3,
2026-11-20). Nothing in Tessera writes into these folders from document, plugin or model input.
Plugin host calls are in-memory edits, `openFile` and `showMessage`. The agent tools only list,
read, find and propose edits. The agent folder's only writer is `pi_rpc`'s setup, with fixed
content.

- **O1:** a process of the same user that replaces a folder on the agent folder's path with a
  link after `Root::open` walked it changes nothing Tessera writes (every write is by the
  descriptor it opened), but pi, which reads the folder by path, can be pointed elsewhere.
- **O1:** a `models.json` someone put in Tessera's agent folder can make pi run provider shell
  helpers (pi `core/provider-composer.js:295`). Tessera never writes that file.

## Rejected

- **Zed's agent panel with ACP and the community `pi-acp` adapter (0.0.34).** It reuses Zed's chat
  UI, but pulls in Zed's whole agent stack (cloud language models, account UI) and adds a
  third-party adapter between Tessera and pi. Kept as an option for an opt-in "agent mode".
- **Calling model providers directly from Rust.** It would duplicate pi's provider, auth and model
  catalog work and ignore the user's pi setup, which is what "integrated with pi" asks for.

## Not decided here

An opt-in agent mode with tools scoped to the document's folder; a model picker; inline
transformation commands. Each comes with its own spec and a negative control like the one above.
