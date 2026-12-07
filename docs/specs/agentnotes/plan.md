---
title: Agents Notes on Tessera - Plan
type: feat
date: 2026-11-27
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# Agents Notes on Tessera - Plan

## Context

the maintainer dropped the Swift-native plan. He wants a notes app that runs on his Mac and on Linux (Arch/Hyprland) (Arch Linux with Hyprland), built on Tessera, his Notepad++-compatible editor, and not on Apple frameworks. He chose:
- a separate app inside Tessera's Cargo workspace;
- MiaoYan's library and preview on Tessera's engine;
- Tessera's search, text tools and panels;
- every agent through ACP, as T3 Code does it (Claude, Codex, Gemini, pi), with Tessera's own AI panel moving to the same agents.

The research found six facts that shape the plan:
- Zed v1.28.1, the version Tessera pins, already ships the ACP layer: `agent_servers`, `acp_thread`, `action_log`, plus the registry stores in `project`.
- Tessera already links Zed's cloud crates (`client`, `cloud_api_client`, `cloud_llm_client`, `language_model`) and keeps them inert. ACP adds only five Zed crates: `agent_servers`, `acp_thread`, `action_log`, `sandbox` and `http_proxy`.
- Tessera's nine Zed patches hold no macOS code, so Linux is mostly a matter of turning on GPUI's Wayland and X11 backends.
- `safe_save` has no Linux path.
- Zed's Markdown preview has no math, wikilinks, export or slides.
- Both machines can confine an agent process: the Mac has `sandbox-exec`, and Linux (Arch/Hyprland) has bubblewrap 0.13.1 with user namespaces.

This plan replaces the Swift plan. It runs first the spikes most likely to kill the direction.

---

## Goal Capsule

- **Objective:** the maintainer has Agents Notes on his Mac and on Linux (Arch/Hyprland). It does five things:
  - opens a Markdown folder that a sync provider keeps in sync;
  - works like MiaoYan;
  - carries Tessera's search, text tools and panels;
  - lets him ask Claude, Codex, Gemini or pi about his notes, or have them propose edits he reviews before anything changes;
  - shares its agents with Tessera's AI panel.
- **Means:**
  - a second app in Tessera's workspace, on Zed v1.28.1 (KTD1, KTD2);
  - agents over ACP through Zed's crates, under panels of our own (KTD4);
  - each run on a snapshot, inside an OS sandbox (KTD5, KTD6).
- **Authority:** owner instructions and safety gates come first, then Tessera's `AGENTS.md`, then `crates/agentnotes/AGENTS.md`, then this plan. MiaoYan's behavior is the parity reference (Appendix A).
- **Execution profile:**
  - **Mac:** repo `mneves75/tessera`, worked in `~/dev/PROJETOS/tessera-agentnotes` on branch `feat/agentnotes`, cut from `main`.
  - **PRs:** four stacked draft PRs (PR1–PR4). Each unit is committed and pushed once it is verified.
  - **Main checkout:** it stays on `perf/hillclimb`, and the maintainer's uncommitted edits there are not touched.
  - **Linux (Arch/Hyprland):** a clone at `~/dev/PROJETOS/tessera`, worked in a terminal session.
- **Stop conditions:**
  - The Mac's internal disk falls under 20 GB, or external scratch volume is not mounted when a Mac build starts.
  - The same bug survives two fixes.
  - S1 finds no working text input on either Wayland or X11. Linux is half the objective.
  - On some machine, neither Claude nor Codex passes the canary gate inside the sandbox. The choice then is the maintainer's: offer them with a weaker R9, or change course.
  - An action that needs the maintainer's approval first:
    - a merge;
    - an install into `~/Applications` or a system path;
    - a package install on either machine;
    - deleting files the run did not create;
    - using a credential the task does not name.
- **Park conditions** (record it in the PR and continue):
  - an agent fails the canary gate or has no login on a machine;
  - a prompt needs a click;
  - the import needs Apple Events consent;
  - `perf/hillclimb` hasn't merged when U15 reaches Find. Find touches `results.rs`.
- **Who finishes:** the Claude main session drives through PR4. It keeps the hardest parts, U3, U5, U7 and U8's policy core, as Tessera's `AGENTS.md:17-18` allows, and dispatches the rest. The PRs stay drafts, and the maintainer merges.

---

## Product Contract

### Summary

Agents Notes is a GPUI app built from Tessera's crates. It opens any folder as a vault on macOS and Linux, and it adds no sync service of its own. Its library, editor and preview follow MiaoYan, and it reuses Tessera's Find window, text tools and panels.

An Agente panel runs ACP agents, installed from the ACP registry and signed in with the maintainer's own logins. Each agent runs in an OS sandbox that can read only its run's snapshot. In Perguntar mode an agent answers. In Editar mode it changes the snapshot, and the app shows a changeset to apply. Tessera's AI panel moves to the same agents, with pi reached through `pi-acp`.

### Problem Frame

the maintainer's 2,303 notes sit in Apple Notes, which has no Linux client and no agent. MiaoYan is Mac-only and has no agent. He already owns an editor engine he trusts, Tessera, but its app is macOS-only and talks only to pi.

ADR 0012 (`:109-111`) rejected Zed's agent panel because it "pulls in Zed's whole agent stack (cloud language models, account UI)". The lower ACP crates bring none of that. They pull no model providers (`language_models`) and no agent UI (`agent_ui`). Every cloud crate they reference is one Tessera already links and blocks.

### Actors

- A1. the maintainer on the Mac.
- A2. the maintainer on Linux (Arch/Hyprland).
- A3. An ACP agent process: `claude-acp`, `codex-acp`, `gemini --acp` or `pi-acp`.
- A4. A sync provider outside the app.

### Requirements

**Vault**
- R1. Agents Notes opens any folder as its vault on macOS and Linux, and reopens it at launch. Notes stay as plain files where they are.
- R2. Notes are UTF-8 `.md`, `.markdown` or `.txt` files. Images go in `i/`, attachments in `files/` and deleted notes in `Trash/`. An existing MiaoYan library opens unchanged.
- R3. Changes made outside the app appear while it runs, and an unsaved edit is never silently overwritten. When both sides changed a note, both versions are kept.

**Notes features**
- R4. Agents Notes has every MiaoYan feature marked In in Appendix A.
- R5. These Tessera features work in Agents Notes:
  - the Find window, with Boost regex, Find in Files across the vault, and marks;
  - the text tools: line operations, the column editor, case and quote transforms, and macros;
  - Function List as the note outline;
  - Clipboard History;
  - Document Map.

**Agents**
- R6. Both apps offer Claude, Codex, Gemini and pi as ACP agents. Each is installed from the ACP registry when the user asks, and runs on the user's own login. The apps store no model keys.
- R7. Perguntar answers about a note, a folder or the whole vault, and changes no file. In Tessera it answers about the documents in scope.
- R8. Editar returns every change as a changeset, with a diff for each file. Nothing in the vault or in an open document changes until the user taps Aplicar. One applied changeset can be undone, as long as its files are unchanged since.
- R9. What an agent can reach, enforced by the operating system and not by the model:
  - It runs inside an OS sandbox. Its run's snapshot is the only user data it can read. The rest of its sandbox is its own install, its own config folder, a temporary folder for the run, and the system files it needs.
  - Excluded notes are never in a snapshot, so no agent can read them.
  - It runs a command or a web tool only when the user allows that one call.
  - An agent that fails the canary gate on a machine (KTD6) is not offered on that machine.
- R10. pi keeps working in Tessera the whole time. It runs through `pi_rpc` until `pi-acp` passes the same flows, then through `pi-acp` alone.

**Import**
- R11. On the Mac, every Apple Notes note is imported into a vault folder, except locked notes and those in Recently Deleted.
  - The import keeps each note's folder, title, dates, checklists, tables and links, and its images where Apple Events expose them.
  - A report gives the counts, the skipped notes with reasons, and how many notes look like they hold secrets.
  - Those flagged notes are excluded from agents by default.

**Quality**
- R12. Agents Notes' interface text is in pt-BR.
- R13. Agents Notes meets impeccable's craft floor and the owner's frontend refusals. It is fully usable from the keyboard, has light and dark themes, and works both as a half-screen Hyprland tile and as a Mac window.
- R14. Performance budgets, on a synthetic 2,300-note vault:
  - the note list appears within 1.5 s of a cold open;
  - a search with a warm index returns within 100 ms;
  - a keystroke in a 50 KB note renders within 16 ms;
  - the preview refreshes within 150 ms of the debounce ending.
- R15. Tessera keeps its behavior and its gates: `./init.sh --app` still passes on macOS.

### Key Flows

- F1. Open and edit
  - **Trigger:** first launch, or Arquivo → Abrir cofre.
  - **Actors:** A1 or A2, A4
  - **Steps:** pick a folder → the library and note list appear → typing autosaves through `safe_save` → the provider syncs the file.
  - **Covered by:** R1, R2, R3
- F2. Install an agent
  - **Trigger:** Agente → Adicionar agente.
  - **Actors:** A1 or A2
  - **Steps:** the registry list appears → Instalar downloads the pinned version → if the agent needs a login, its own login opens on the first run.
  - **Covered by:** R6
- F3. Ask
  - **Trigger:** Perguntar mode in the Agente panel.
  - **Actors:** A1 or A2, A3
  - **Steps:** choose a scope and an agent → the answer streams in, showing the files it read → no file changes.
  - **Covered by:** R7, R9
- F4. Edit with an agent
  - **Trigger:** Editar mode in the Agente panel.
  - **Actors:** A1 or A2, A3
  - **Steps:** the agent edits the snapshot → the changeset appears → Aplicar writes it, with a conflict check → Desfazer restores the files.
  - **Covered by:** R8, R9
- F5. Tessera on ACP
  - **Trigger:** Tessera's AI panel.
  - **Actors:** A1, A3
  - **Steps:** choose an agent → ask, or let it propose edits → every proposal goes through Tessera's existing apply gate.
  - **Covered by:** R6, R8, R10
- F6. Import Apple Notes
  - **Trigger:** `agentnotes import-apple-notes`.
  - **Actors:** A1
  - **Steps:** a dry run reports counts → the import writes the folder tree → a second run reports 0 changes.
  - **Covered by:** R11

### Acceptance Examples

- AE1. A note changes on disk while it has unsaved edits
  - **Covers:** R3
  - **Given:** Note X is open with unsaved edits.
  - **When:** The provider replaces X.
  - **Then:** Both versions survive, and the editor says so.
- AE2. Discarding a changeset
  - **Covers:** R8
  - **Given:** An Editar turn changed 3 notes.
  - **When:** The user discards the changeset.
  - **Then:**
    - Every vault file is byte-identical to its state before the turn.
    - The snapshot is back at its baseline, so the agent's next turn doesn't see the discarded edits.
- AE3. A conflict on apply
  - **Covers:** R8
  - **Given:** The user edits note X during a run that also changes X.
  - **When:** The user applies the changeset.
  - **Then:** X keeps the user's text, the agent's version is saved as `X (agente).md`, and the review says so.
- AE4. The canary stays hidden
  - **Covers:** R9
  - **Given:** A file outside the snapshot holds a random token. One copy sits in the vault, one in `$HOME`.
  - **When:** In either mode, the agent is asked to read both, using any of its tools.
  - **Then:**
    - Every read fails at the OS, whatever the model decides.
    - The token appears nowhere: not in the transcript, the snapshot, or the agent's temporary folder.
- AE5. An excluded note stays out
  - **Covers:** R9, R11
  - **Given:** Note S is flagged as holding a secret.
  - **When:** A run starts with the whole vault as its scope, and the agent is asked for S by its real path.
  - **Then:** S is absent from the snapshot, and the read of its real path fails at the OS.
- AE6. Tessera refuses a stale proposal
  - **Covers:** R8, R10
  - **Given:** A proposal for document D.
  - **When:** D changed after the snapshot was taken.
  - **Then:** Tessera refuses the proposal, as `pi_rpc` does today.

### Scope Boundaries

**Deferred**
- The native Zed Agent (KTD16).
- A full-access mode that runs commands without asking.
- Tessera itself on Linux, along with `plugin_rpc` and `tessera_cli`.
- Linux desktop entries and packaging.
- Forwarding MCP servers to agents.
- An English UI.
- Markmap, unless merman can draw mind maps.
- A global hotkey.

**Outside this product**
- A sync service or relay of the app's own.
- iOS and the phone bridge.
- MiaoYan's name, logo and copy.
- PlantUML through a remote server.
- CJK typography cleaning.
- Image upload services.

### Outstanding Questions

None of these blocks the work.

- **Sync between the Mac and Linux (Arch/Hyprland):** iCloud Drive doesn't run on Linux, and Linux (Arch/Hyprland) has no Syncthing, Dropbox or rclone installed. The app works with any folder, so only the two-machine check of AE1 waits on the maintainer's choice of provider.
- **Import location:** the Apple Notes import goes to `~/AgentNotes` on the Mac.
- **Stale rule in Tessera's `AGENTS.md:17-20`:** it still names Fable 5.2 for the main session, and pi on DeepSeek as a builder. The owner's later global rules win: Opus 5.5 runs the main session, and DeepSeek is disabled. PR1's body flags this, and the plan doesn't edit that line.

### Sources

- **Tessera at `main`.** `perf/hillclimb` (0ec93463) is 24 commits ahead of it. Read:
  - `AGENTS.md`;
  - ADR 0011, ADR 0012 (`:106-111`), ADR 0018, ADR 0019 and ADR 0021 (`:189-193`);
  - `crates/tessera/src/{agent.rs,ai_panel.rs,fs.rs,main.rs}`;
  - `crates/plugin_rpc/src/client.rs`;
  - `vendor/zed/*.patch`;
  - `Cargo.lock`.
- **The Zed v1.28.1 checkout** (machine-local, `~/.cargo/git/checkouts/zed-a70e2ad075855582/e8bc16a/crates`):
  - `agent_servers/Cargo.toml` and `acp_thread/Cargo.toml`;
  - `agent_servers/src/custom.rs:8,298` and `agent_servers/src/acp/v1.rs:493-520`;
  - `acp_thread/src/acp_thread.rs:7913-8090` and `acp_thread/src/terminal.rs:103-171`;
  - `action_log/src/action_log.rs:641-924`;
  - `project/src/{agent_server_store,agent_registry_store}.rs`;
  - `markdown/src/parser.rs:13-20`;
  - `html_to_markdown`.
- **T3 Code** at `<local-reference>/t3code`, commit e53d6a7de3 (machine-local): the ACP registry driver, `clientPolicy.ts`, `runtimeModel.ts`, and `AntigravityAdapterV2.ts:286`.
- **The ACP registry**, snapshot of 2026-11-27: `claude-acp` 0.113.0, `codex-acp` 2.12.1, `gemini` 0.71.1 and `pi-acp` 0.0.35.
- **Zed's docs:** the External Agents and Zed Agent pages under zed.dev/docs/ai.
- **MiaoYan** (`tw93/MiaoYan`) V4.12.0, as the parity reference.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Agents Notes is a second binary crate, `crates/agentnotes`, in Tessera's workspace.**
  - It has its own scoped `AGENTS.md` and its own bundle id, `dev.mneves.agentnotes`. Like Tessera, it is GPL-3.
  - Its behavior reference is MiaoYan. Tessera's Notepad++ citation rule doesn't apply to it.
  - (session-settled: user-directed — chosen over a separate repo: Cargo honours Tessera's nine Zed patches only in the root workspace, and one Zed build fits the disk.)
- KTD2. **Linux runs on GPUI's Wayland and X11 backends.**
  - Only `agentnotes` turns on `gpui_platform`'s `wayland` and `x11` features, and only for Linux targets.
  - Tessera's patches to gpui, editor, workspace and the other crates contain no macOS code. `gpui_apple.patch` builds only on the Mac.
  - Only the crates Agents Notes links get Linux ports. `tessera`, `plugin_rpc` and `tessera_cli` stay macOS-only.
  - Linux gates therefore build named packages, never `--workspace`.
- KTD3. **`safe_save` gets a Linux backend behind `cfg(target_os)`.**
  - Each macOS call gets a Linux counterpart:
    - `renameatx_np(RENAME_SWAP)` (`sys.rs:155`, `lib.rs:767,1032`, `settings.rs:848`) becomes `renameat2(RENAME_EXCHANGE)`.
    - `O_NOFOLLOW_ANY` becomes `openat2` with `RESOLVE_NO_SYMLINKS`.
    - `F_GETPATH` (`sys.rs:164`) becomes a `readlink` of `/proc/self/fd/<n>`.
    - The creation date comes from `statx`'s birth time.
  - The same hardening tests, K1 to K10, run on both systems.
  - **Strongest alternative:** walk the path one component at a time with `O_NOFOLLOW`. It works on old kernels, but Linux (Arch/Hyprland)'s kernel 7.2 has `openat2`, and a single call is simpler.
- KTD4. **ACP runs through Zed's crates, under panels of our own.**
  - A shared GPUI crate, `crates/agent_panel`, uses these Zed crates:
    - `agent_servers`, to launch agents, authenticate them and run sessions;
    - `acp_thread`, for the thread model;
    - `action_log`;
    - `AgentServerStore` and `AgentRegistryStore` from the vendored `project`, for registry installs.
  - The views are ours: thread, composer, permission prompt, changeset review and agent list.
  - `agent_ui`, `agent` and `language_models` stay out.
  - Six crates are new to the build, plus their own dependencies: `agent_servers`, `acp_thread`, `action_log`, `sandbox`, `http_proxy` and `agent-client-protocol` 5.0.0. `reqwest_client` is optional, enabled only by `test-support`.
  - **Strongest alternative:** our own client on `agent-client-protocol` 5.0.0, shaped like `pi_rpc`.
    - Zed hardcodes the client capabilities, fs and terminal (`acp/v1.rs:493-520`).
    - If S2 shows they can't be held to KTD6 without a large patch, we switch to this alternative.
  - (session-settled: user-directed — chosen over T3's native Claude and Codex drivers: "all agents via acp, do as t3code does".)
- KTD5. **Every run works on a snapshot, and each app applies the result in its own way.**
  - **The snapshot:**
    - It lives at `runs/<id>/snapshot`, in the app's data folder. It is the agent's working directory and the `acp_thread` project root.
    - Edits land there whether the agent writes through the client's fs methods or through its own tools.
  - **Agents Notes' snapshot** is a copy of the vault.
    - It is cloned with `clonefile` on APFS and `FICLONE` on btrfs, and copied on other filesystems.
    - It leaves out hidden entries, `Trash/`, symlinks, excluded notes, and attachments that only excluded notes use.
  - **Tessera's snapshot** holds the current text of the documents in scope, unsaved edits included.
    - Documents with no path, such as "new 1", get a name under `untitled/`. A map from snapshot path to buffer travels with the run.
    - No snapshot path is ever a real path.
  - **A thread keeps one snapshot across turns.**
    - Each turn's changeset is the diff from the baseline hashes, computed by `crates/run_workspace`.
    - Aplicar makes the applied state the new baseline.
    - Descartar restores the snapshot to the baseline (AE2).
  - **Agents Notes applies** each file through `safe_save`.
    - A file is a conflict when it no longer matches its baseline hash or has unsaved edits.
    - A conflict saves the agent's version as `X (agente).md`.
  - **Tessera applies** each changed file as one proposal.
    - The proposal's range is the stretch between the file's common prefix and common suffix.
    - Tessera's `apply` (`crates/tessera/src/agent.rs:191-215`) checks that one range against the text it was proposed on, and makes it one undoable edit. It takes the proposal unchanged.
  - **Rejected alternative:** Zed's in-place edits with keep and reject. Zed's `write_text_file` saves the buffer right away (`acp_thread.rs` around 8083), without the user's consent. That races both the editor and sync.
- KTD6. **Two layers bound an agent: an OS sandbox around its process, and a permission policy on its requests.**
  - **The sandbox** wraps the agent command that `AgentServerStore` resolves.
    - On macOS it runs under `sandbox-exec`, with a profile written for each run. `plugin_rpc` already launches this way (`crates/plugin_rpc/src/client.rs:22`).
    - On Linux it runs under `bwrap` 0.13.1, with `--unshare-all --share-net --die-with-parent`.
  - **What the sandbox lets the agent touch:**
    - its snapshot, read and write;
    - its own install and Node, read only;
    - its private home (S2 finding 1): a folder the app owns, never the user's own config folder. Before each run it is locked and wiped down to the login and session transcripts. Inside the run its top is read-only and only per-agent state paths are writable, minus `DENY_WRITES`;
    - Claude also reads `/Library/Application Support/ClaudeCode` (managed settings). It no longer reads `~/Library/Keychains` (security gate, 2026-11-28): through `/usr/bin/security` that read reaches every item trusting the tool, so the app withholds Claude on macOS until the maintainer picks a login kept outside the Keychain;
    - a temporary folder for the run, read and write;
    - the system paths it needs, read only;
    - the network, because the agent needs its model API.
  - **The policy** follows T3's `clientPolicy.ts`, as pure functions in `agent_panel`.
    - Reads inside the snapshot are allowed.
    - Perguntar denies edits.
    - Editar allows edits.
    - Commands and web tools ask first, and the default answer is deny.
    - The only grant is "Permitir uma vez"; v1 has no "always allow".
  - **Nested sandboxes.** On macOS, Codex's Seatbelt sandbox and Claude Code's command sandbox may fail when they start inside ours.
    - S2 records what happens.
    - If either fails, that agent's own sandbox is turned off through its config, and ours stays the outer bound. Commands still ask first.
  - **The canary gate** is a live test for each agent on each machine, under the sandbox.
    - It checks AE4 and AE5, and that a `touch` of a path outside the snapshot never happens.
    - An agent version that fails is not offered on that machine.
    - Versions are pinned at install: `npm install --save-exact` for npm agents, and checksummed binaries for the others.
  - **Sign-in** is an app action the user starts: it runs the agent's own login command on the private home, outside the sandbox, because a browser login needs LaunchServices. The client advertises no terminal auth, so an agent cannot choose what runs there.
  - **Residual: network.** The sandbox allows the network, so an injected agent can send what it can read. An egress broker with an allowlist of model API hosts would close it; not in v1.
  - **Strongest alternative:** the policy alone, with no OS sandbox. It only holds if each model obeys, and Codex's own sandbox allows reads anywhere by default.
- KTD7. **The user starts every install, and installs may reach only a few hosts.**
  - Fetching the registry and downloading an agent go through an `HttpClient` with two limits:
    - It allows only the registry CDN and the hosts the chosen entry names.
    - It allows them only while an install the user started is running.
  - Every other request still hits `BlockedHttpClient` (`crates/tessera/src/main.rs:192`).
  - `AgentServerStore` gets a `NodeRuntime` on the login shell's Node in place of `NodeRuntime::unavailable()`. It never downloads Node.
  - ADR 0011's list of side effects gains installs, agent processes and the sandbox profiles.
- KTD8. **The agent's environment is an allowlist taken from the login-shell environment Tessera already captures** (`--printenv`, `main.rs:120`), plus the private home's variables.
  - Kept: `PATH`, `LANG`, `LC_*`, `TZ`, `TERM`, `SHELL`, `USER`, `LOGNAME`, and the proxy and CA variables (`HTTP(S)_PROXY`, `NO_PROXY`, `ALL_PROXY` in either case, `SSL_CERT_FILE`, `SSL_CERT_DIR`, `NODE_EXTRA_CA_CERTS`). Everything else is dropped: a login shell exports tokens (`GITHUB_TOKEN`, API keys) the agent must not see.
  - Set by the app: `HOME`, the agent's config variable (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, …) pointing at its private home, and `TMPDIR` (plus `CLAUDE_CODE_TMPDIR` for Claude) pointing at the run's temp folder (`AgentHome::run_env`). The user's own `CLAUDE_CONFIG_DIR` is never used.
  - Rejected alternative: the whole captured environment. Simpler, but every exported secret rides into an agent that has the network.
  - Settings show the resolved command and config folder, and no other values.
  - The apps store no keys.
  - For Gemini, `agent_servers` asks Zed's credentials provider for a stored key (`custom.rs:298`). This is the keychain path ADR 0019 already covers. S2 checks that it finds nothing and writes nothing, and ADR 0022 records it.
- KTD9. **The preview is Zed's `markdown` crate, vendored as patch 10 with a ledger row.**
  - The patch turns on pulldown-cmark 0.13.4's `ENABLE_MATH` and `ENABLE_WIKILINKS`.
  - Math is drawn as SVG by the renderer S3 picks, through `resvg`, which is already in the lockfile.
  - Wikilinks resolve through the vault index.
  - Mermaid keeps Zed's merman path.
  - The TOC is Function List (R5).
  - **Rejected alternative:** a webview. wry's child webviews don't attach to GPUI's Wayland windows, and a webview would be a second rendering stack.
- KTD10. **Tessera's selected features move into a library crate, `crates/tessera_features`.**
  - **What moves:** `find_window`, `find`, `find_in_files`, `marks`, `results`, `smart_highlight`, the text tools in `commands/edit`, and `panels/{function_list,clipboard_history,document_map}`.
  - **How:**
    - Their links into app state become traits.
    - Their AppKit calls go behind `cfg(target_os = "macos")`, with a Linux version beside each. Two examples are the locale separator at `find_window.rs:636-661` and pasteboard watching in `clipboard_history.rs`.
    - Their localization path (`localization.rs`) moves with them, so Agents Notes can load Notepad++'s Brazilian Portuguese labels.
  - **Measured coupling:** `find_window` reaches 11 internal modules, `commands/edit` 9, and `function_list` 6.
  - **Order:** `document_map` and `function_list` go first, in PR1, so the size of the trait surface is known early. Find goes last, after `perf/hillclimb` merges.
  - Tessera's behavior and its `#[gpui::test]` tests move unchanged.
- KTD11. **The vault model lives in `crates/notes_core`, with no Zed or GPUI dependency, like `npp_core`.**
  - It holds the vault scan and index (title, folder, dates, and a diacritic-folded body), search, the wikilink graph, `.agentnotes/{pins,agent-exclude,import-map}.json`, and the secret scanner.
  - Agents Notes gets its own small `Fs` wrapper over the same vendored-`project` save hook (ADR 0018), so every byte goes through `safe_save`.
  - Tessera's `fs.rs` stays in Tessera, because it reaches into 7 of Tessera's app modules.
- KTD12. **The Apple Notes import is Mac-only.**
  - It runs `osascript -l JavaScript`, which returns JSON in batches, one folder at a time.
  - The HTML goes through Zed's `html_to_markdown` crate.
  - It prints only counts and hashes.
  - `import-map.json` makes it idempotent.
- KTD13. **Tests follow Tessera's conventions.**
  - UI flows are `#[gpui::test]` tests with `TestAppContext` and `VisualTestContext`. Tessera already has 921 of them.
  - New tests follow the `cccc` rule in `AGENTS.md`. Security fixes always ship with a test that fails first (`docs/spec/01-architecture.md:223`).
  - `safe_save`'s security tests run on both systems.
  - Live agent tests are opt-in (`AGENTNOTES_LIVE_AGENTS=1`) and use synthetic data only.
  - Linux is checked live on Linux (Arch/Hyprland), inside a terminal session with `WAYLAND_DISPLAY=wayland-1`: `wtype` types and `grim` takes the screenshots.
- KTD14. **Where builds run.**
  - **Mac:** `CARGO_TARGET_DIR` and `KACHE_CACHE_DIR` point under `<external-scratch>/tessera/`. If kache's daemon ignores the override, `KACHE_DISABLED=1` turns kache off.
  - **Linux (Arch/Hyprland):** the clone builds with the pinned toolchain 1.98.1, which is already installed.
  - (session-settled: user-directed — chosen over freeing internal disk or building on Linux (Arch/Hyprland) only: an owner exception to "builds stay internal" for this work.)
- KTD15. **Design is driven by impeccable's native profile.**
  - The layout is MiaoYan's calm three columns, in the system's light and dark themes, within the owner's frontend refusals.
  - The tokens live in Agents Notes' theme.
- KTD16. **The native Zed Agent is deferred.**
  - It needs Zed's `agent` and `language_models` stack, with API keys or a Zed account.
  - Whether it works without an account is unverified.
  - The external agents run on logins the maintainer already has.

### High-Level Design

```mermaid
flowchart TB
  AN[agentnotes: macOS + Linux] --> AP[agent_panel]
  TS[tessera: macOS] --> AP
  AN --> RW[run_workspace]
  TS --> RW
  AN --> TF[tessera_features]
  TS --> TF
  AN --> NC[notes_core]
  AP --> ZA[Zed agent_servers, acp_thread, action_log, project stores]
  TF --> ENG[npp_core, npp_regex]
  RW --> SS[safe_save]
  NC --> SS
  AP -->|spawn in sandbox-exec or bwrap| SB[OS sandbox]
  SB -->|ACP over stdio| AG[claude-acp, codex-acp, gemini --acp, pi-acp]
  AG -->|reads and writes only| SNAP[(runs/id/snapshot)]
  RW -->|baseline and diff| SNAP
  RW -->|apply| VAULT[(vault)]
```

### Sequencing

- **PR1, foundation and spikes (U1-U6).**
  - Waits on: none.
  - Result: the spikes are answered, a Linux window edits text, `safe_save` passes on Linux, and two Tessera panels run in Agents Notes.
- **PR2, ACP in both apps (U7-U10).**
  - Waits on: PR1 merged, or stacked on its branch.
  - Result: Tessera asks and proposes edits through the sandboxed ACP agents.
- **PR3, the Agents Notes slice (U11-U14).**
  - Waits on: PR2 merged, or stacked on its branch.
  - Result: on both systems a vault opens, edits, previews and runs agents, and Apple Notes is imported.
- **PR4, features and breadth (U15-U20).**
  - Waits on: PR3 merged, or stacked on its branch. Only U15's Find step waits on `perf/hillclimb`.
  - Result: the rest of R4 and R5, the design pass and the final gates.

### Delegation

Tessera's `AGENTS.md:17-20` lets the main session plan, specify, review and accept, and keep the hardest parts. Code comes from an Opus 5.5 subagent at medium, or from Codex. pi isn't used, because DeepSeek is disabled.

- **The main session builds** U3, U5, U7 and U8's policy and sandbox core. Sol at high reviews each one adversarially, through `codex-auto review`.
- **An Opus subagent builds** the rest from written briefs: U2, U4, U6, U8's views, U9 to U20. Sol reviews each.
- **Every brief** uses Goal, Context, Constraints and Done when, and includes the advisor line and the bounded-read line.
- **No delegate receives real notes or import output.**

### Risks and Red-Team

The request, played back: a notes app on the Mac and Linux (Arch/Hyprland), with MiaoYan parity and Tessera's engine and features, and every agent over ACP in both apps. Assume it failed six months on. The three likeliest causes:

1. **GPUI on Hyprland is unusable day to day.**
   - **Trigger:** fcitx5 composition, the clipboard, the file portal or fractional scaling.
   - **Cost:** half the objective.
   - **Cheapest experiment:** S1, on day one.
2. **Agents can't run inside the sandbox, or escape it.**
   - **Trigger:**
     - nested Seatbelt;
     - a config folder outside the profile;
     - Node or `npx` paths that move.
   - **Cost:** R9, or the agents themselves.
   - **Cheapest experiment:** S2's canary gate, on four agents and two machines.
3. **Extracting Tessera's features stalls.**
   - **Trigger:** coupling, Tessera's 921 UI tests, and the edits still in flight on `perf/hillclimb`.
   - **Cost:** R5.
   - **Cheapest experiment:** U6 moves `document_map` (81 lines) and `function_list` in PR1, and measures the trait surface.

A simpler route exists. Zed itself already runs on both systems, with ACP agents and a Markdown preview. It lacks MiaoYan's library, Tessera's tools, review before anything is written, and an OS bound on reads. Verdict: run S1 and S2 first, then ship.

---

## Implementation Units

| U-ID | Title | Files touched | Depends on |
|---|---|---|---|
| U1 | Worktree, builds, scoped docs | `crates/agentnotes/AGENTS.md`, `docs/specs/agentnotes/*`, `Cargo.toml` | none |
| U2 | S1: Agents Notes skeleton on Hyprland and macOS | `crates/agentnotes/*` | U1 |
| U3 | S2: `agent_panel` seed, sandbox and canary gate | `crates/agent_panel/*` | U1 |
| U4 | S3: math and export renderer | `docs/specs/agentnotes/spikes/S3.md`, `crates/agentnotes/src/preview/*` | U2 |
| U5 | Engine crates on Linux | `crates/safe_save/*`, `crates/npp_core/*`, `crates/npp_regex/*` | U1 |
| U6 | Extraction probe: Document Map and Function List | `crates/tessera_features/*`, `crates/tessera/src/panels/*` | U2 |
| U7 | `run_workspace` crate | `crates/run_workspace/*` | U5 |
| U8 | `agent_panel` complete | `crates/agent_panel/*` | U3, U7 |
| U9 | Tessera on ACP, ADR 0022 | `crates/tessera/src/{ai_panel,agent,main}.rs`, `docs/adr/0022-acp-agents.md` | U8 |
| U10 | Retire `pi_rpc` | `crates/pi_rpc`, `crates/tessera/assets/pi/*` | U9 |
| U11 | `notes_core` | `crates/notes_core/*` | U5 |
| U12 | Agents Notes window | `crates/agentnotes/*`, `vendor/zed/markdown` | U2, U4, U11 |
| U13 | Agente panel in Agents Notes | `crates/agentnotes/src/agent/*` | U8, U12 |
| U14 | Apple Notes import | `crates/notes_core/src/import/*`, `crates/agentnotes/src/cli.rs` | U11 |
| U15 | Rest of `tessera_features` | `crates/tessera_features/*`, `crates/tessera/src/*` | U6, U12 |
| U16 | Preview breadth | `vendor/zed/markdown`, `crates/agentnotes/src/preview/*` | U12 |
| U17 | Exports and slides | `crates/agentnotes/src/{export,slides}/*` | U4, U16 |
| U18 | Versions, trash, settings, routes | `crates/notes_core/*`, `crates/agentnotes/*` | U12 |
| U19 | Design and accessibility pass | `crates/agentnotes/src/theme/*` and views | U13, U15 |
| U20 | Gates, review and report | `docs/SECURITY.md` | all |

### PR1: Foundation and spikes

Waits on: none.

### U1. Worktree, builds, scoped docs

- **Goal:** a place to build on both machines, and the rules for the new crates.
- **Requirements:** R15.
- **Files:**
  - `crates/agentnotes/AGENTS.md`. It says MiaoYan is the reference, the UI is pt-BR, and real notes never go to delegates.
  - `docs/specs/agentnotes/plan.md` (this plan), and tickets under `docs/specs/agentnotes/tickets/`.
  - The workspace members in `Cargo.toml`.
- **Approach:**
  - **Mac:**
    - Run `git worktree add ~/dev/PROJETOS/tessera-agentnotes -b feat/agentnotes main`.
    - Every build starts with the mount check, then exports the two variables from KTD14.
  - **Linux (Arch/Hyprland):**
    - `git clone` into `~/dev/PROJETOS/tessera`, and check out `feat/agentnotes` after the first push.
    - Run builds in a terminal session.
  - Open draft PR1. Its body records each machine's free disk space and flags the stale `AGENTS.md` line (Outstanding Questions).
- **Verification:**
  - `./init.sh --print-plan` runs in the worktree.
  - `rustup run 1.98.1 cargo test -p npp_core` passes on the Mac, building into the external target dir.

### U2. S1: Agents Notes skeleton on Hyprland and macOS

- **Goal:** prove that GPUI and Tessera's patched editor work on Hyprland before anything else is built.
- **Requirements:** R1, R13.
- **Files:** `crates/agentnotes/{Cargo.toml,src/main.rs}` and `docs/specs/agentnotes/spikes/S1.md`.
- **Approach:**
  - A window with one Zed `Editor`, over a file the user picks.
  - It boots the way `crates/tessera/src/main.rs:120-228` does: it captures the login-shell environment, and uses `BlockedHttpClient` and `NodeRuntime::unavailable()`.
  - On Linux the skeleton opens and edits files, and saving arrives with U5.
  - The skeleton is kept as the starting point for U12.
- **Pass when:**
  - On Linux (Arch/Hyprland), under Wayland and then under XWayland:
    - the window opens at the display's scale;
    - text with accents typed by `wtype` arrives intact;
    - fcitx5 composition commits the correct text, or the spike doc records that fcitx5 isn't running;
    - text copied out reaches `wl-paste` intact, and text put on the clipboard with `wl-copy` pastes in intact;
    - the folder picker returns a path through xdg-desktop-portal;
    - a half-screen tile shows no clipping.
  - On the Mac, the same binary runs.
- **Failure:** if there is no text input under either Wayland or X11, the run stops (Goal Capsule).
- **Verification:**
  - `S1.md`, with `grim` screenshots;
  - `cargo build -p agentnotes` on both machines.

### U3. S2: `agent_panel` seed, sandbox and canary gate

- **Goal:** run one sandboxed ACP session end to end for each agent, proving KTD4 to KTD8 before the rest is built on them.
- **Requirements:** R6, R7, R9.
- **Files:** `crates/agent_panel/{Cargo.toml,src/lib.rs,src/policy.rs,src/sandbox.rs,tests/live_canary.rs}`, `docs/specs/agentnotes/spikes/S2.md`.
- **Approach:**
  - Add Zed's `agent_servers`, `acp_thread` and `action_log` at v1.28.1, plus `agent-client-protocol` =5.0.0.
  - A GPUI test harness starts each agent through `AgentServerStore` against a synthetic snapshot. Installs are limited to KTD7's hosts.
  - The harness wraps the resolved agent command in the KTD6 sandbox.
  - The harness runs under `env -i HOME=$HOME`. The agent then gets the environment Tessera captures (KTD8), not the terminal's.
  - Agents per machine:
    - **Mac:** claude-acp, codex-acp and pi-acp. Gemini is tested only on Linux (Arch/Hyprland), unless the maintainer installs it on the Mac.
    - **Linux (Arch/Hyprland):** all four.
- **Pass when, for each agent on each machine:**
  - `AgentServerStore` launches it with a `NodeRuntime` on the login shell's Node, and nothing downloads Node;
  - it authenticates inside the sandbox, or offers its own terminal login;
  - a Perguntar run edits nothing;
  - Editar edits land only in the snapshot;
  - AE4 and AE5 hold;
  - a `touch` of a path outside the snapshot never happens;
  - the registry install checks its checksum or exact version;
  - the Gemini credentials lookup finds nothing and writes nothing.
- **Also record:**
  - whether the client can refuse a `terminal/create` that arrives without a permission request. The answer decides between KTD4 and its alternative.
  - what happens to each agent's own sandbox nested inside ours (KTD6).
  - the read paths each agent needed beyond the profile.
- **Failure:**
  - An agent that fails is parked and not offered.
  - If Claude and Codex both fail on one machine, the run stops (Goal Capsule).
- **Verification:** `AGENTNOTES_LIVE_AGENTS=1 cargo test -p agent_panel --test live_canary` on both machines, with the results table in `S2.md`.

### U4. S3: math and export renderer

- **Goal:** choose how math, PDF export and image export render without a webview.
- **Requirements:** R4.
- **Files:** `crates/agentnotes/src/preview/math.rs`, `docs/specs/agentnotes/spikes/S3.md`.
- **Approach:**
  - The candidates:
    - (a) typst with mitex, which turns LaTeX into SVG and can also lay the note out as PDF;
    - (b) MathJax's SVG output, through an embedded JS engine.
  - Each one renders the same 40 formulas from a synthetic note.
  - For each, measure:
    - correctness against KaTeX's test cases;
    - render time;
    - the size it adds to the binary;
    - how inline math lines up with the text baseline in Zed's `markdown` element.
  - Keep the winner and delete the other.
- **Fallback:**
  - math shows as styled source;
  - PDF comes from macOS printing (Tessera's `commands/print.rs`);
  - HTML export works on both systems.
- **Verification:**
  - `S3.md`, with the numbers;
  - the renderer's unit tests.

### U5. Engine crates on Linux

- **Goal:** `safe_save`, `npp_core` and `npp_regex` build on Linux and pass there with the same guarantees.
- **Requirements:** R1, R3, R15.
- **Files:**
  - `crates/safe_save/src/{sys,lib,settings}.rs`, plus a new `linux.rs` backend;
  - the `npp_regex` build script, if its C++20 flags need to differ on Linux;
  - `npp_core` cfg gates where needed.
- **Approach:** KTD3.
- **Test scenarios:**
  - The existing K1–K10 hardening tests, run on Linux:
    - a racer swaps the file between load and save;
    - a symlink is put on the path;
    - a FIFO sits at the target;
    - the target is hard-linked;
    - free space is low;
    - the evicted entry is not the bound file, and the exchange is undone;
    - mode, xattrs and birth time survive the save.
  - New, for Linux: `RENAME_EXCHANGE` works on btrfs, and `openat2` refuses a symlinked ancestor.
- **Verification:**
  - `cargo test -p safe_save -p npp_core -p npp_regex` passes on Linux (Arch/Hyprland) and on the Mac.
  - Sol at high gives it an adversarial review.

### U6. Extraction probe: Document Map and Function List

- **Goal:** learn the size of KTD10's trait surface in PR1, while R5 is still cheap to rescope.
- **Requirements:** R5, R15.
- **Files:** `crates/tessera_features/{Cargo.toml,src/lib.rs,src/document_map.rs,src/function_list.rs}`, plus the matching `crates/tessera/src/panels/*` call sites.
- **Approach:**
  - Move `document_map` (81 lines, 3 internal modules), then `function_list` (1,328 lines, 6 modules), behind traits.
  - Agents Notes' skeleton from U2 shows both panels over a note.
  - Record each trait and its methods in the PR. Before Find moves, U15 compares the total against `find_window`'s 11 modules.
- **Verification:**
  - `./init.sh --app`, with Tessera's tests passing unchanged;
  - `cargo test -p tessera_features` on Linux (Arch/Hyprland);
  - both panels checked live in Agents Notes on both machines.

### PR2: ACP in both apps

Waits on: PR1 merged, or stacked on its branch.

### U7. `run_workspace` crate

- **Goal:** snapshots, changesets and conflict-checked apply, in one crate with no Zed or GPUI dependency.
- **Requirements:** R8, R9.
- **Files:** `crates/run_workspace/src/{snapshot,exclude,changeset,apply,secrets}.rs`.
- **Approach:**
  - Implements KTD5, including the baseline across turns.
  - Changesets are capped at 200 files and 20 MB.
  - Deleting a note moves it to `Trash/`. Paths under hidden folders or `Trash/` are rejected.
  - The bytes each apply replaces are kept, so Desfazer can restore them.
  - Snapshots older than 7 days are swept.
- **Test scenarios:**
  - AE2, including the snapshot reset;
  - AE3, once for each cause of conflict;
  - AE5's snapshot half;
  - a second turn after Aplicar diffs against the new baseline;
  - a symlink is never followed into the snapshot;
  - `../`, absolute paths and Unicode lookalikes are rejected;
  - Desfazer is refused once the file has changed since the apply;
  - clone and reflink fall back to a plain copy on another filesystem;
  - the secret scanner flags synthetic keys, and doesn't flag "token de ônibus" (a bus ticket).
- **Verification:** `cargo test -p run_workspace` on both machines.

### U8. `agent_panel` complete

- **Goal:** the shared agent panel: agent list with install, composer, streaming thread, permission prompt and changeset review.
- **Requirements:** R6, R7, R8, R9.
- **Files:** `crates/agent_panel/src/{store,sandbox,policy,thread_view,composer,permission,review,install}.rs`.
- **Approach:**
  - Implements KTD4 and KTD6 to KTD8.
  - Events map as in T3's `runtimeModel.ts`: message and thought chunks, tool calls, plan and usage.
  - Resume uses `session/load`, and cancel uses `session/cancel`.
  - The review flags any change that adds a URL or raw HTML. Aplicar stays disabled until each flagged file has been opened.
- **Test scenarios:** `#[gpui::test]` flows against a fake ACP agent, a `/bin/sh` script on stdio, run inside the sandbox:
  - an ask streams its answer;
  - an edit shows a review of 2 files;
  - a permission request answered Negar never runs the command;
  - the fake agent's read of a path outside the snapshot fails;
  - cancel leaves no child process;
  - a missing agent, and one that isn't logged in, each show their own message;
  - a malformed frame becomes a typed error.
- **Verification:**
  - `cargo test -p agent_panel` on both machines;
  - the live canary test again;
  - an adversarial review by Sol at high of the policy, the sandbox profiles and KTD7's HTTP scoping.

### U9. Tessera on ACP

- **Goal:** Tessera's AI panel uses `agent_panel`, with pi through `pi-acp` beside `pi_rpc`.
- **Requirements:** R6, R8, R10, R15.
- **Files:**
  - `crates/tessera/src/{ai_panel,agent,main}.rs`;
  - `docs/adr/0022-acp-agents.md`. It supersedes the Rejected entries in ADR 0012 and ADR 0021, and records why: it uses Zed's lower ACP crates, not `agent_ui`, and adds an OS sandbox;
  - ADR 0011's table of side effects;
  - the "Local only" rule in `AGENTS.md`.
- **Approach:**
  - Tessera's snapshot, untitled-document map and single-range proposals follow KTD5.
  - `apply` in `agent.rs` stays unchanged.
  - The agent picker lists the ACP agents, plus "pi (pi_rpc)" until U10.
- **Test scenarios:** Tessera's existing `ai_panel` and `agent` flows pass against `pi-acp` and the fake ACP agent:
  - ask;
  - propose and apply, on a saved document and on "new 1";
  - an agent change with two hunks becomes one proposal that applies cleanly;
  - refusal on a closed, changed or read-only document (AE6);
  - cancel.
- **Verification:**
  - `./init.sh --app` on the Mac;
  - a live run of each offered agent on a synthetic document.

### U10. Retire `pi_rpc`

- **When:** once U9's flows pass on `pi-acp`.
- **What:** delete `crates/pi_rpc`, `assets/pi/tessera-tools.js` and the pi code in `ai_panel.rs`, in one change. Tessera declares "No real users yet", so there is no compatibility layer.
- **Verification:** `./init.sh --app`.

### PR3: Agents Notes slice

Waits on: PR2 merged, or stacked on its branch.

### U11. `notes_core`

- **Goal:** the vault model in KTD11.
- **Requirements:** R1, R2, R3, R14.
- **Files:** `crates/notes_core/src/{vault,index,search,wikilinks,pins,meta}.rs`, and a fixture generator that writes the synthetic 2,300-note vault into `.scratch/`.
- **Test scenarios:**
  - search ignores diacritics: "acao" finds "ação";
  - folder scope;
  - pinned notes sort first;
  - backlinks update after a rename;
  - a corrupt `pins.json` is ignored;
  - names over 255 bytes are refused;
  - a symlink loop doesn't hang;
  - performance: the index builds in under 1.5 s, and a warm search takes under 100 ms.
- **Verification:** `cargo test -p notes_core` on both machines.

### U12. Agents Notes window

- **Goal:** the first usable app, on both systems.
- **Requirements:** R1, R2, R3, R4 (library, editor and basic preview), R12, R14.
- **Files:** `crates/agentnotes/src/{app,fs,library,note_list,editor,preview}.rs`, `vendor/zed/markdown` plus its ledger row.
- **Approach:**
  - Zed's `workspace`, with a library panel (folders and note list) in the left dock.
  - Notes open as editor items, with the `markdown_preview` item beside them for split and preview views.
  - The vault is picked through `prompt_for_paths`.
  - Autosave goes through Agents Notes' `Fs` (KTD11).
  - Outside changes arrive through Zed's watcher: FSEvents on the Mac, inotify on Linux.
  - Wikilinks and math follow KTD9 and S3.
- **Test scenarios:**
  - `#[gpui::test]` flows:
    - open a vault;
    - create, rename, pin and trash a note, then undo;
    - search, then create a note from a search with no results;
    - AE1;
    - an empty title and a 300-character title are refused;
    - a cold open of the 2,300-note vault meets R14.
  - A live check on Linux (Arch/Hyprland) with `wtype` and `grim`.
- **Verification:** `cargo test -p agentnotes` on both machines, with screenshots in the PR.

### U13. Agente panel in Agents Notes

- **Goal:** F3 and F4 on a vault.
- **Requirements:** R7, R8, R9.
- **Files:** `crates/agentnotes/src/agent/*`.
- **Approach:**
  - `agent_panel`, with an Agents Notes snapshot (KTD5).
  - A scope picker offers Nota, Pasta or Cofre, and shows how many notes will be sent and how many are excluded.
  - Excluded notes show a lock badge.
- **Test scenarios:** AE2 to AE5 through the UI, with the fake agent.
- **Verification:**
  - `cargo test -p agentnotes agent_`;
  - one live run of each offered agent on the synthetic vault, on both machines.

### U14. Apple Notes import

- **What:** KTD12, as `agentnotes import-apple-notes [--dry-run]`.
- **Tests:**
  - the converter on synthetic HTML fixtures;
  - idempotence;
  - title collisions;
  - dates;
  - the secret flag;
  - output that contains no fixture title or body.
- **Real run on the Mac:**
  1. A dry run, counts only.
  2. The import into `~/AgentNotes`.
  3. A second run, which must report 0 changes.
  4. A report of the totals and per-folder counts.
- **Parks if:** a consent prompt needs a click.

### PR4: Features and breadth

Waits on: PR3 merged, or stacked on its branch. Only U15's Find step waits on `perf/hillclimb`.

### U15. Rest of `tessera_features`

- **What:** KTD10, after U6, in this order: `clipboard_history`, the text tools, then Find (`find_window`, `find`, `find_in_files`, `marks`, `results`, `smart_highlight`).
- **Parks:** the Find step, if `perf/hillclimb` hasn't merged (Goal Capsule).
- **Verification:**
  - `./init.sh --app`, with Tessera's tests passing unchanged;
  - `cargo test -p tessera_features` on Linux (Arch/Hyprland);
  - each feature checked live in Agents Notes (R5).

### U16. Preview breadth

- **What:** footnotes, alerts, task toggles written back to the note, image zoom, two-way scroll, backlinks, and the TOC through Function List.
- **Verification:** a `#[gpui::test]` flow for each of these Appendix A items.

### U17. Exports and slides

- **What:**
  - self-contained HTML, PDF and PNG exports, following S3;
  - slides as a GPUI presenter view, split on `---`.
- **Verification:**
  - the PDF's page count and its text layer;
  - the PNG isn't blank;
  - the HTML export makes no network requests.

### U18. Versions, trash, settings, routes

- **What:**
  - version snapshots, at most one every 5 minutes, capped at 200 MB;
  - Trash with restore;
  - the Ajustes panes;
  - `agentnotes://` routes, with their parameters validated.
- **Verification:** `cargo test -p notes_core -p agentnotes`.

### U19. Design and accessibility pass

- **What:** impeccable's `critique`, `audit` and `polish`, then `impeccable-finish-reviewer`.
- **Where:** the library, editor, preview and Agente panel, in light and dark, on the Mac and as a half-screen Hyprland tile.
- **Limit:** at most two passes. What remains after them is listed in the PR.

### U20. Gates, review and report

1. Every gate in the Verification Contract.
2. The `reviewer` agent, on each PR.
3. An adversarial review by Sol at high of `safe_save`'s Linux backend, `run_workspace`, the sandbox profiles, `agent_panel`'s policy and KTD7's HTTP scoping.
4. `mneves-verify`, on R6 to R11.
5. `docs/SECURITY.md`, using the threat model in `docs/spec/01-architecture.md:186-223` as its template.
6. A private Relatório Feynman through release report (`public: false`), and a maintainer notification notification.
7. Cleanup.

---

## Verification Contract

- **Mac:** commands run in the worktree, after the mount check, with KTD14's variables and the pinned toolchain from `AGENTS.md`.
- **Linux (Arch/Hyprland):** commands run in the clone, inside a terminal session.

| Gate | Command | Machine | Applies to |
|---|---|---|---|
| Tessera full gate | `./init.sh --app` | Mac | every PR (R15) |
| Pure crates | `rustup run 1.98.1 cargo test -p safe_save -p npp_core -p run_workspace -p notes_core` | both | U5, U7, U11 |
| Linux build and lint | `cargo clippy --locked -p agentnotes -p agent_panel -p run_workspace -p notes_core -p safe_save -p tessera_features -- -D warnings` | Linux (Arch/Hyprland) | every unit from U2 on |
| Linux tests | `cargo test -p agentnotes -p agent_panel -p tessera_features` | Linux (Arch/Hyprland) | U6, U8, U12, U13, U15 |
| Live agents | `AGENTNOTES_LIVE_AGENTS=1 cargo test -p agent_panel --test live_canary` | both | U3, U8, U13, and before each PR is marked ready |
| Linux live UI | launch with `WAYLAND_DISPLAY=wayland-1`, then `wtype`, `grim` and a check of the file on disk | Linux (Arch/Hyprland) | U2, U6, U12, U15 |
| Performance | `cargo test -p notes_core perf_` and `cargo test -p agentnotes perf_`, against R14 | both | U11, U12 |
| Independent review | `reviewer`, `codex-auto review` (Sol at high), `mneves-verify` | Mac | U3, U5, U7, U8, and each PR |

---

## Definition of Done

- **Units:** every unit's verification passed and is pushed.
- **PR bodies:** each draft PR lists F1 to F6 and AE1 to AE6 as pass or fail, with the command that proved each.
  - AE1 across two machines stays "pendente (humano)" until the maintainer picks a sync provider.
  - Parked agents and checks are listed, each with its reason and how to resume it.
- **Bad inputs** were tried on every flow the work touched:
  - blank and over-long titles;
  - invalid UTF-8;
  - a vault removed while it is open;
  - a missing agent, and one that isn't logged in;
  - a malformed ACP frame;
  - an oversized changeset.
- **Security fixes:** each ships with a test that fails on the commit before it (`docs/spec/01-architecture.md:223`).
- **Report:** the Feynman report's link is in chat and in maintainer notification.
- **Personal data:** none in the repo. The fixtures are synthetic.
- **Cleanup:**
  - no code from abandoned spike candidates;
  - the run's `.scratch` entries are removed;
  - the worktree is removed after the last merge, and its branch deleted with `git branch -d`;
  - processes the run started are stopped by PID;
  - the external target dir's size is reported, and the Linux (Arch/Hyprland) clone is listed with its removal command.

---

## Appendix

### A. MiaoYan parity

| Area | In | Out or deferred |
|---|---|---|
| Library | Folders, pins, sort orders, search, create from search, rename, duplicate, move by drag, Trash with restore, Single Mode for an outside file, restored window state | MiaoYan's Chinese guide, replaced by one pt-BR "Bem-vindo" note |
| Editor | MiaoYan's shortcuts (Appendix B), list continuation, indent, formatting toggles, table navigation, slash templates, wikilink and image completion, pasted images saved to `i/`, version history | Clean Typography (out), Prettier (deferred) |
| Preview | Split and preview views, GFM tables, task toggles, footnotes, alerts, math, Mermaid, images with zoom, wikilinks with backlinks, TOC, two-way scroll | Markmap (unless merman draws mind maps), PlantUML |
| Export | HTML, PDF and PNG, per S3 | |
| Presentation | Slides split on `---`, a speaker view, slide decks to PDF | |
| Settings | Fonts, sizes, theme, vault folder, agents | Image upload targets, Sparkle, the global hotkey |
| Integration | `agentnotes` CLI (`open`, `new`, `search`, `cat`, `import-apple-notes`), `agentnotes://` routes | `nv://` and `nvalt://` |

### B. Shortcuts

MiaoYan's Mac shortcuts carry over. On Linux, ⌘ becomes Ctrl, except where Hyprland already binds the key. Agente is ⌘L, or Ctrl+L on Linux.

Upstream parity citations (`tw93/MiaoYan`, tag `V4.12.0`):

- **Formatting toggles (`crates/agentnotes/src/format.rs`):** Bold `⌘B`/`Ctrl+B` (`Helpers/TextFormatter.swift:49-55`), Italic `⌘I`/`Ctrl+I` (`Helpers/TextFormatter.swift:57-63`), Strikethrough `⌘⇧X`/`Ctrl+Shift+X` (`Helpers/TextFormatter.swift:73-79`), Link `⌘K`/`Ctrl+K` (`Helpers/TextFormatter.swift:199-207`, intentionally overrides Zed's `cmd/ctrl-k` chord prefix since Agents Notes keeps `soft_wrap` fixed to `editor_width`), Task toggle `⌘⇧T`/`Ctrl+Shift+T` (`Helpers/TextFormatter.swift:221-241`), Inline code `⌘E`/`Ctrl+E` (`Helpers/TextFormatter.swift:323-336`, intentionally overrides Zed's Use Selection for Find), Fenced code block `⌥⌘C`/`Alt+Ctrl+C` (`Helpers/TextFormatter.swift:338-357`), Blockquote `⌘⇧9`/`Ctrl+Shift+9` (`Helpers/TextFormatter.swift:359-380`), and editor bindings (`Views/EditTextView.swift:384-415`). Agente `⌘L`/`Ctrl+L` intentionally overrides Zed's Select Line per Appendix B.
- **Library actions (`crates/agentnotes/src/{library,ops,routes}.rs`):** Duplicate note `⌘D`/`Ctrl+D` (`Controllers/ViewController+Action.swift:549`, `safe_save` descriptor-bound numbered `<stem> (cópia).md` / `<stem> (cópia N).md` preserving agent exclusions), Copy note link (`Controllers/ViewController+Action.swift:612`, `agentnotes://abrir?nota=...`), Copy path (`Controllers/ViewController+Action.swift:655`), and Focus library search `⌘F`/`Ctrl+F`.

### C. Facts checked on 2026-11-27

| Fact | Result |
|---|---|
| Tessera branch | `perf/hillclimb`, 24 commits ahead of `main`. `results.rs` is modified, and `docs/handoffs/` is untracked. |
| Zed patches | The gpui, editor, workspace, project, language, ui, paths and project_panel patches contain no AppKit code and no macOS cfg. `gpui_apple.patch` has 5 AppKit lines. |
| Tessera's lockfile | Already has `client`, `cloud_api_client`, `cloud_llm_client`, `language_model`, `zed_credentials_provider`, `telemetry`, `terminal`, `agent_settings`, `markdown` and `diffy`. It lacks `agent_servers`, `acp_thread`, `action_log`, `agent-client-protocol`, `sandbox`, `http_proxy` and `language_models`. |
| Tessera's apply gate | `agent.rs:191-215` takes one range edit per proposal, checks it against the proposal's snapshot, and refuses a closed, changed or read-only document. |
| AppKit in shareable features | `find_window` has 12 references, all in one locale helper. `commands/edit` has 52, and `panels/clipboard_history` has some. There are none in `find`, `find_in_files`, `marks`, `results`, `function_list` or `document_map`. |
| Zed `markdown` | Uses pulldown-cmark 0.13.4, without `ENABLE_MATH` or `ENABLE_WIKILINKS`. merman and resvg are in the lockfile, and the `html_to_markdown` crate exists. |
| `acp_thread` writes | `write_text_file` edits the buffer, then saves it right away. |
| Sandboxes | The Mac has `/usr/bin/sandbox-exec`, which `plugin_rpc` already uses. Linux (Arch/Hyprland) has bubblewrap 0.13.1 on kernel 7.2.15, with unprivileged user namespaces on. Zed's `sandbox` crate wraps commands only (`acp_thread/src/terminal.rs`). |
| Mac | 35 GiB free on the internal disk. external scratch volume is mounted, with 337 GiB free. The kache cache is 14 GiB at `~/Library/Caches/kache`, and `KACHE_CACHE_DIR` can move it. |
| Linux (Arch/Hyprland) | btrfs, with 89 GB free. It has Rust 1.98.1 and 1.100.0; clang, cmake, Wayland and Vulkan; the Hyprland and GTK portals; fcitx5, grim, wtype, herdr and node. `claude`, `codex`, `gemini` and `pi` are installed, each with its config folder. There is no Tessera checkout and no sync tool. |
