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
| **Document & note writes** | Every note/document byte goes through `safe_save` (`NotesFs` / `TesseraFs` via vendored `project` `BufferWriter`, ADR 0018): `openat2(RESOLVE_NO_SYMLINKS)` on Linux, `O_NOFOLLOW_ANY` on macOS, atomic `RENAME_EXCHANGE`/`renameatx_np`, revision checks, and `0700` data/versions folders. | `cargo test -p safe_save` (123 on Linux), `agentnotes` vault confinement tests |
| **Vault confinement** | `NotesFs::check_save_place`, `routes::parse` + `cli::confined_note_path`, preview image loader, and HTML exporter reject `..`, absolute paths, symlinks, hidden folders, and overlapping data/vault paths. | `a_save_stays_in_the_vault`, `paths_that_leave_the_vault_are_refused`, `cat_and_search_respect_vault_boundaries`, `loads_vault_image_with_strict_confinement` |
| **Agent OS sandbox (KTD6)** | `agent_panel::sandbox` wraps every agent under `sandbox-exec` (macOS) or `bwrap --unshare-all --share-net --die-with-parent --new-session` (Linux). Only the run's snapshot (`runs/<id>/snapshot/`) is visible (read-only in Perguntar, read-write in Editar). Private `AgentHome` is locked and wiped to persisted login/transcripts before every run, and kept transcript folders are stripped of `DENY_WRITES` names and links; on macOS `DENY_WRITES` also blocks hooks/settings/plugins/MCP configs during the run. System reads cover `/usr`'s own folders, never `/usr/local`. Tool calls are allowed unasked only when every location and every path in the call's input resolve inside the snapshot (a dangling link or an unclassified lookup failure asks). | `cargo test -p agent_panel` (`enforced_macos`, `adversarial`, `refusals`, `run`) |
| **Client capability refusals** | Vendored `agent_servers` (patch 11) advertises `terminal(false)`, no `fs/*`, and no `terminal-auth`, and rejects `terminal/create`, `fs/read_text_file`, `fs/write_text_file` unconditionally. | `crates/agent_panel/tests/refusals.rs` |
| **Snapshot & exclusion gate (KTD5)** | `run_workspace` snapshots via descriptors bound to the root (never following symlinks), omits hidden entries, `Trash/`, and `.agentnotes/agent-exclude.json` (fail-closed if unreadable), caps changesets at 200 files / 20 MiB, flags URL/HTML additions for mandatory inspection, and applies via `safe_save` with conflict copies (`X (agente).md`) or Tessera's single-range `agent::apply` (AE6). | `cargo test -p run_workspace` (55 on Linux, 57 on macOS), `agentnotes` `agent_*` tests, `tessera` `acp_snapshot_proposes_two_hunks_and_refuses_stale_ae6` |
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
6. **`safe_save` NotDurable recovery:** if the folder fsync fails after publication (EIO), the save returns `SaveError::NotDurable`. The editor keeps its old binding, so its next save reports `FileChangedOnDisk`, and Tessera's Replace in Files logs the file as unwritten although it was written. Content is never lost.
7. **macOS durability:** `safe_save` uses `fsync`, not `F_FULLFSYNC`, so a save reported as durable on macOS can still be lost on power failure before the drive flushes its cache.
8. **Renames without a folder fsync:** `rename_bound`, Trash moves and `restore_trashed` do not fsync the folders they change, so a crash right after can undo the rename.
9. **`run_workspace` undo of agent copies:** undo checks an agent copy's identity, not its bytes, before moving it to the Trash; an edit made after that check goes to the Trash with it (recoverable) instead of refusing the undo.
10. **`run.json` drift:** if writing `run.json` fails after the baselines are updated, the in-memory run is ahead of the one on disk.
11. **Import and snapshot are not serialized:** an Apple Notes import running while an agent snapshot is taken is not locked against it; exclusions are written before the notes they cover, so the window is a note without its newest edit, not an unprotected secret.
12. **Preview decoders:** WebP, PNG and JPEG have no decoded-size limit (GIF is capped at 128 MiB decoded), so a crafted attachment can use a large amount of memory when previewed.
13. **PDF export:** characters outside WinAnsi print as `?`; the export notice lists them.
14. **Restore race:** an edit made within the file scanner's delay right after a version restore can show a conflict prompt (seen in a test, not checked in the app).
15. **vendor/zed fd-set Low:** reported in the pinned upstream copy and not fixed, since `vendor/zed` is never edited.
16. **Replace All in a note ignores an early stop:** `tessera_features::find::replace_all_in_text` drops `outcome.stopped`, so a stopped replace is reported as complete.
