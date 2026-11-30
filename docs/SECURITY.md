# Security Model — Tessera & Agents Notes

Template: [docs/spec/01-architecture.md](spec/01-architecture.md#threat-model). Covers Tessera
(`crates/tessera`), Agents Notes (`crates/agentnotes`), and their shared crates (`safe_save`,
`run_workspace`, `agent_panel`, `notes_core`, `tessera_features`).

## Threat model

### In scope: the attacker can

- **T1 — Shape what the app reads.**
  - Any note, Markdown file, attachment, HTML from Apple Notes, vault folder layout, symlink, or
    `agentnotes://` URL handed to Agents Notes, and any document/config file opened in Tessera.
  - Any formula (`$...$`, `$$...$$`) passed to the embedded MathJax QuickJS engine.
- **T2 — Run as a plugin or external ACP agent.**
  - A plugin speaks only `plugin_rpc` inside `sandbox-exec` (ADR 0020).
  - An ACP agent (`claude-acp`, `codex-acp`, `gemini --acp`, `pi-acp`) is treated as untrusted
    code that may be prompt-injected by note or document contents (OWASP LLM01 / LLM06). It can
    attempt path traversal, symlink planting inside its snapshot, client `fs/*` or `terminal/*`
    requests, config/hook persistence, or secret exfiltration from environment variables.
- **T3 — Be another local user (not admin).**
  - Can read any file whose mode bits or ACL allow it, including during staging/creation windows.
    Data folders (`0700`), snapshots, note versions (`0700`), agent homes, settings, and conflict
    copies must never become readable to other local users.
- **T4 — Take the model's output.**
  - All agent replies, tool call inputs, diffs, and proposed changesets are untrusted text.

### Out of scope: accepted and recorded

- **O1 — Any process running as the same OS user.** Covers modifying files/symlinks inside the
  app's data directory or user vault outside the app, or racing file metadata changes on files the
  same user owns (ADR 0012, ADR 0018, ADR 0020, ADR 0021, ADR 0022).
- **O2 — Admin/root, kernel vulnerabilities, and physical access.**
- **O3 — The user acting on purpose.** Explicitly approving a single command/web permission,
  applying a reviewed changeset, or running an explicit command.

## Enforced trust boundaries

| Boundary | Enforcement | Proof |
|---|---|---|
| **Document & note writes** | Every note/document byte goes through `safe_save` (`NotesFs` / `TesseraFs` via vendored `project` `BufferWriter`, ADR 0018): `openat2(RESOLVE_NO_SYMLINKS)` on Linux, `O_NOFOLLOW_ANY` on macOS, atomic `RENAME_EXCHANGE`/`renameatx_np`, revision checks, and `0700` data/versions folders. | `cargo test -p safe_save` (125 on Linux), `agentnotes` vault confinement tests |
| **Vault confinement** | `NotesFs::check_save_place`, `routes::parse` + `cli::confined_note_path`, preview image loader, and HTML exporter reject `..`, absolute paths, symlinks, hidden folders, and overlapping data/vault paths. | `a_save_stays_in_the_vault`, `paths_that_leave_the_vault_are_refused`, `cat_and_search_respect_vault_boundaries`, `loads_vault_image_with_strict_confinement` |
| **Agent OS sandbox (KTD6)** | `agent_panel::sandbox` wraps every agent under `sandbox-exec` (macOS) or `bwrap --unshare-all --share-net --die-with-parent --new-session` (Linux). Only the run's snapshot (`runs/<id>/snapshot/`) is visible (read-only in Perguntar, read-write in Editar). Private `AgentHome` is locked and wiped to persisted login/transcripts before every run, and kept transcript folders are stripped of `DENY_WRITES` names and links; on macOS `DENY_WRITES` also blocks hooks/settings/plugins/MCP configs during the run. System reads cover `/usr`'s own folders, never `/usr/local`. Every permission request an agent sends is asked: the user answers each one, except a mode switch and any change in Perguntar, which are refused. A tool an agent runs without sending a request is bounded by the sandbox alone. "Permitir uma vez" answers only while every location (path and line) and the whole raw input are unchanged since they were drawn. | `cargo test -p agent_panel` (`enforced_macos`, `adversarial`, `refusals`, `run`) |
| **Client capability refusals** | Vendored `agent_servers` (patch 11) advertises `terminal(false)`, no `fs/*`, and no `terminal-auth`, and rejects `terminal/create`, `fs/read_text_file`, `fs/write_text_file` unconditionally. | `crates/agent_panel/tests/refusals.rs` |
| **Snapshot & exclusion gate (KTD5)** | `run_workspace` snapshots via descriptors bound to the root (never following symlinks), omits hidden entries, `Trash/`, and `.agentnotes/agent-exclude.json` (fail-closed if unreadable), caps changesets at 200 files / 20 MiB, flags URL/HTML additions for mandatory inspection, and applies via `safe_save` with conflict copies (`X (agente).md`) or Tessera's single-range `agent::apply` (AE6). | `cargo test -p run_workspace` (65 on Linux), `agentnotes` `agent_*` tests, `tessera` `acp_snapshot_proposes_two_hunks_and_refuses_stale_ae6` |
| **Environment allowlist (KTD8)** | Agents run under `env -i` with only allowlisted locale/PATH/proxy/CA variables plus private home vars; shell secrets (`GITHUB_TOKEN`, API keys) are stripped. | `agent_panel` sandbox env tests, `tessera` `acp_launch_carries_only_the_allowlist_and_the_private_home` |
| **Scoped installs (KTD7)** | `BlockedHttpClient` blocks all background network traffic; `ScopedHttpClient` opens a window per install, only to the ACP registry CDN and the chosen entry's pinned hosts, each redirect hop checked. npm runs with a cleared environment, blank user/global configs, a private cache, a pinned `--registry`, `--ignore-scripts`, no git or remote specs, and `--min-release-age=7`, out only through a per-install loopback proxy that tunnels `CONNECT registry.npmjs.org:443` and refuses everything else; installs pin `--save-exact`. | `agent_panel::install` tests, `agent::setup` tampering tests |
| **MathJax QuickJS sandbox** | `preview/math.rs` runs vendored MathJax 4.1.3 (SHA-256 manifest verified) on a dedicated QuickJS thread with strict heap and wall-clock time limits and no filesystem/network/eval host bindings. | `preview::math::tests::*` (including self-expanding macro & runaway recovery) |
| **Zero-network HTML export** | `export/html.rs` injects `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:;`, escapes raw HTML, strips `javascript:`/`vbscript:`/`data:` links, and replaces remote `<img>` URLs with inert placeholders. | `export::tests::html_export_has_zero_network_requests_and_embeds_csp_math_and_local_images` |
| **Apple Notes import privacy** | `notes_core::import` flags potential secrets with `scan_secrets` into `.agentnotes/agent-exclude.json` and emits only counts, folder totals, skip counts, and SHA-256 hashes (never titles or note text). | `notes_core::import::tests::report_summary_and_debug_never_leak_titles_or_bodies` |

## Known residuals

1. **Outbound network inside agent sandbox (v1):** Agents require outbound HTTPS to reach their model API; a prompt-injected agent can exfiltrate data from its snapshot over the network. Closing this requires an allowlisting egress proxy (deferred past v1).
2. **macOS Keychain & Claude withholding:** Reading `~/Library/Keychains` inside Seatbelt allows `/usr/bin/security` to access every item trusting that tool. `sandbox.rs` denies Keychain reads and macOS builds withhold Claude until a login outside Keychain is selected (`07bdd054`, `d43a949b`).
3. **`pi-acp` parked (R10 / U10):** `pi` has no built-in shell permission gate, violating KTD6's "commands ask first". `pi-acp` stays parked and Tessera retains `pi_rpc` beside ACP until a permission-gate extension is shipped.
4. **`safe_save` Linux mode/ACL TOCTOU (O1/O2, ADR 0018):** Mask check added in `ac9e3bec`; remaining race requires multiple concurrent metadata mutations by the file's owner or root and is accepted under O1/O2 (`d187bacb`).
5. **npm `min-release-age=7` cooldown:** npm is given `--min-release-age=7` itself; registry entries newer than 7 days fall back to the newest validated release older than the cooldown (`970ec06b`).
6. **`safe_save` unsynced saves:** an error from a save always means the file still holds its old bytes. A folder `fsync` that fails after publication (EIO) does not fail the save: it returns `Saved::unsynced` with the error. Agents Notes reports it in Aplicar, Desfazer and import, and an export it could not confirm is only logged. Its editor, its settings and Tessera keep the save as saved and say nothing. `unsynced: None` only says each `fsync` returned 0 (residual 7). Content is never lost.
7. **macOS durability:** `safe_save` uses `fsync`, not `F_FULLFSYNC`, so a save reported as durable on macOS can still be lost on power failure before the drive flushes its cache.
8. **Renames without a folder fsync:** `rename_bound`, Trash moves and `restore_trashed` do not fsync the folders they change, so a crash right after can undo the rename.
9. **`run_workspace` undo of agent copies:** undo checks an agent copy's identity, not its bytes, before moving it to the Trash; an edit made after that check goes to the Trash with it (recoverable) instead of refusing the undo.
10. **`run.json` drift:** if writing `run.json` fails after the baselines are updated, the in-memory run is ahead of the one on disk until a retry succeeds. Desfazer stays offered while that bookkeeping is pending.
11. **Vault lock scope:** a snapshot, an import (planned and published under the lock), an exclusion-list save and every Agents Notes move of a note (rename, Trash, restore and their undo, through `notes_core::NoteMove`) are serialized by `notes_core::VaultLock`, a `flock` on the vault root's descriptor. A move saves the destination as excluded before the file moves. The lock is advisory: Tessera does not take it, and a same-user process (O1) can ignore it. It has not been run on macOS, SMB or NFS vaults. An exclusion change or a move made while a snapshot or import holds the lock is refused with a warning, not retried, and a damaged exclusion list refuses every move.
12. **Preview decoders:** WebP, PNG and JPEG have no decoded-size limit (GIF is capped at 128 MiB decoded), so a crafted attachment can use a large amount of memory when previewed. A gzip-compressed SVG is refused before it is parsed.
13. **PDF export:** characters outside WinAnsi print as `?`; the export notice lists them.
14. **Restore race:** an edit made within the file scanner's delay right after a version restore can show a conflict prompt (seen in a test, not checked in the app).
15. **vendor/zed fd-set Low:** reported in the pinned upstream copy and not fixed, since `vendor/zed` is never edited.
16. **Replace All in a note ignores an early stop:** `tessera_features::find::replace_all_in_text` drops `outcome.stopped`, so a stopped replace is reported as complete.
17. **New files on volumes without an exclusive rename:** Aplicar's new files and agent copies keep `safe_save`'s check-then-rename fallback on volumes without `RENAME_EXCL` (FAT, SMB), so a file another writer creates at that name between the check and the rename is replaced. Exports and imports are create-only and refuse such volumes instead.
18. **Restore always excludes:** the Trash keeps no record of a note's folder or exclusion (a run's Aplicar trashes without one), so every note the Lixo restores to the vault's top is listed as excluded, under the vault lock, before it moves, and the window says so; the user includes it again by hand. A trashed note's old place stays listed, and those entries stay if the note never comes back. The library's Desfazer of a Trash remembers whether the note was excluded and lists its old place again before it moves back, in case the entry is gone. A re-import under a new title lists the new place and keeps the old place's entry, so Aplicar's Desfazer, which keeps no record, also brings a note back excluded; an old place's entry stays after the note is gone, which can only keep a later note at that name out. The list names nothing under `Trash/`: an entry there stops every snapshot. If the move fails after the destination is listed, the destination stays listed although nothing moved.
19. **Every tool call asks:** there is no auto-approval and no "always", so a run prompts for every read, search, edit and command the agent asks permission for. Asking is the control: no check made before a tool runs binds the file it then opens. A prompt shows the first 8 locations and a count of the rest; a hidden location that changes is drawn again before "Permitir uma vez" counts, but the user sees only the count change. A location's line is never drawn, even for a visible location: a changed line refuses the stale click and redraws a prompt that looks the same. A bare command that looks like JSON is rendered the same as JSON input, and padding made of plain spaces is not shown visibly; a size line and an overflow notice show that there is more.
20. **npm egress:** the npm process keeps normal network access to its registry (residual 1). Its CONNECT proxy, which allows only the registry host, is cooperative and has no per-install authentication, so another process of the same user could use it while an install runs (O1).
21. **Node outside a known layout:** an agent may read and run only the Node executable, unless Node lives in an nvm, Homebrew Cellar, Volta, fnm, asdf or mise folder. A Node that needs libraries elsewhere fails to start; it is not given more access. On macOS, Homebrew's `node` loads libraries from other kegs, so it has not been verified to start under the sandbox.
22. **Agent environment:** `HOME` is the user's real home, masked on Linux and denied on macOS except for the paths the profile grants. Proxy variables that are not, as written, a bare `scheme://host[:port]` URL with an optional `/` (no credentials, path, query, fragment or backslash) are dropped. `NO_PROXY` and `no_proxy` are forwarded as they are, unchecked.
23. **Startup through the vault root's alias:** a path given at launch through a link to the vault root itself is accepted; a link anywhere below the root is refused.
24. **Agent-writable `.snapshot.tmp`:** a directory an agent in Editar creates at `.snapshot.tmp` makes every retry of Desfazer's snapshot restore fail after the vault steps are done, and a running agent can change what that restore stages; no excluded note enters the snapshot through it.
25. **A refused rename can exclude another note:** an excluded note renamed onto a taken name lists the new place before the move reports the name taken, so the note already there leaves agents' reach; the list errs toward excluding. Restore checks the name first.
26. **A Busy refusal consumes the library's undo:** when the vault lock is held elsewhere, an undo refused as Busy is not offered again; the note stays where it is.
27. **Preview and snapshot resolve some links differently:** invalid UTF-8 escapes decode alike, but a local link with a colon before its first slash, and NFC against NFD spellings, can resolve to different attachments in the preview and in the snapshot's exclusion marking.
28. **Option ids are trusted:** a permission request whose options share an id gets that id back, so an adapter that gives "Permitir" and "Rejeitar" the same id reads a refusal as it likes. The agent behind that adapter could run the tool without asking, so the sandbox, not the prompt, is the boundary here.
29. **An agent Tessera finds on `PATH`:** it may read and run only its npm package (`node_modules/<name>` or `node_modules/@scope/<name>`) or, outside one, its executable alone, never the rest of the folder it was found in (`agent_panel::sandbox::agent_reach`). An install that keeps its dependencies outside the package (Bun, pnpm, a Volta shim) fails to start; it is not given more access.
30. **Tessera offers edits to open documents only:** an ACP run's new files, deletions and changes that are not UTF-8 text are named in the panel's status and cannot be applied from Tessera, and edits past the 64 that may wait for review are counted there and dropped.
31. **Recently Deleted by name:** an account's trash is the top-level folder named "Recently Deleted" or "Apagadas Recentemente". On a Mac in another language its notes are imported as an ordinary folder, and a top-level folder of the user's with exactly one of those names is skipped.
32. **Withholding is a fixed list:** Agents Notes withholds Claude on macOS and Tessera offers a fixed set of agents. Neither reads the results of `live_canary` on the machine, so an agent version that fails the canary there is still offered until the list changes.
33. **Skipped notes are counted, not named:** the import report gives how many notes were skipped for each reason (locked, Recently Deleted, unreadable), never which ones, since titles stay out of reports.
