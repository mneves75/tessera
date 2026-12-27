# ADR 0021 — Agent CLI over a user socket, and an opt-in AI agent mode with Tessera-defined tools

Status: accepted, 2026-11-18 (main session decisions for M9; recorded 2026-11-19). Numbered 0021
because 0020 is reserved for M8's plugin ADR, which runs in parallel from the same base.

## Decisions

### Agent CLI

- A small binary in the bundle, `Contents/MacOS/tessera-cli` (crate `tessera_cli`, no Zed). The
  user may install a `tessera` symlink to it; Tessera never installs it system-wide.
- It talks to the running app over a Unix socket, `tessera-cli.sock` in the per-user temp folder
  (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, a folder only the user can enter). Both ends check the
  peer's uid with `getpeereid(2)` against their own effective uid. `TESSERA_CLI_SOCKET` names
  another path (tests use a temporary folder).
- The socket's folder, the default and an override's alike, is opened by descriptor
  (`O_NOFOLLOW | O_DIRECTORY`) and must be, by `fstat` on it, the user's and mode 0700, or the app
  serves no CLI. Each binder holds an exclusive lock on that validated directory descriptor
  through the socket check and bind, so a second process waits for the first to listen before
  it checks for a stale socket. The socket is bound under umask 0177, so it is 0600 from creation.
  An entry already at the path is removed only when
  `fstatat(AT_SYMLINK_NOFOLLOW)` on the folder's descriptor shows a socket of the user that no app
  answers (stale), and still the same entry after that probe, and then by `unlinkat` on the same
  descriptor, so a path component swapped meanwhile cannot redirect the removal; a file, link,
  folder or another user's socket is refused and named, never removed.
- Replies are written off the UI thread, by a 5 s deadline; a client that stops reading is
  dropped, so it cannot freeze the app. At most 8 replies are written at once per listener
  (`MAX_REPLY_WRITERS`); a client answered while 8 are in flight is dropped unanswered, so clients
  that stop reading cannot make the app start threads without end.
- Commands: `open <files> [-n line] [-c col]`, `list`, `goto <line> [col]`, `run <IDM_* name or
  id>`, `text <file>` (an open document's text, read-only), `wait <files>` (opens them and returns
  when each is closed, so `EDITOR="tessera wait"` works).
- `run` performs only editor commands. Its allowlist is derived, not written out: every command
  Tessera performs is classified next to what performs it, as acting only on the editor and its
  open documents or as reaching past them (the disk, the clipboard, a directory listing, another
  program, a URL or the network). Each command module splits its names into `STAYS_IN` and
  `REACHES_OUT`; `menus.rs` lists the Zed-performed ones (`ZED_STAYS_IN`, `ZED_REACHES_OUT`, a test
  checking them against the action each dispatches) and classifies its own paths (File > Open and
  Import Style Themes reach out, a language pick or line-ending and Convert to conversion stays,
  Encode in and the character sets reach out). `menus::reach` reads them; `run` performs a command
  only when it is `Reach::Editor` and refuses it, with an error naming it, otherwise. A table test
  fails when any performed command is unclassified. Find in Files (its folders), Preferences and
  the Style Configurator (the configuration files they save) reach out. Refused so: Save, Save As, Save All, Save a Copy, Reload,
  Move to Trash, Open, Open file under caret and its folder, every cut, copy and paste (the
  marked-lines ones and the to-clipboard ones included), path completion (it lists the folder
  on its own thread, one lookup at a time, at most 4,096 entries within 250 ms, a stuck one set
  aside after 2 s, at most 4 threads, EDIT-PATHC-1), the digests and Debug
  Info (their Copy), Summary (the file's dates on disk), Encode in and the character sets (the file
  is read again), Search on Internet, View Current File in a browser, Open Containing Folder,
  Open in Default Viewer, the ? menu links, printing, macro playback and Exit (it writes the
  session, the snapshots and `config.xml` with no one asked; final review 7). Closing stays: its
  only disk write is the user's own answer to the unsaved-work question. Re-audited 2026-11-20:
  no other `STAYS_IN` command writes a file; the preferences and session are written only at quit
  and by the dialogs that reach out. Zed's own workspace state (its database under Tessera's data
  folder: open tabs, window bounds; ADR 0011) is written as the editor changes; that is
  Zed's state, not a user file, and `run` adds nothing to it a keystroke would not. A command Tessera
  performs later stays refused until it is classified.
- Threat model (2026-11-19): a process of the same user outside the App Sandbox already has the
  user's file access, so the CLI must add no authority beyond the user's own; a sandboxed app
  cannot reach the 0700 socket folder. `run` stays editor-only even so.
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
  (read-only; literal text, below). They carry a `tessera_` prefix because pi has a built-in
  `find` tool, and an allowlist naming `find` could enable it.
- The proposal review and chat answer encode every hidden character matching the editor's
  `is_invisible` predicate as `<U+XXXX>` while Apply, Replace and Copy keep the original text
  byte-exact. Render reads open document titles only (`agent::open_documents`); a tool call
  copies only the one document it names, and a read only the 64 KiB slice it returns (2026-11-29,
  audit 0.6.0 ticket 03). Review actions address a stable proposal ID.
- The tools live in a pi extension Tessera ships (`crates/tessera/assets/pi/tessera-tools.js`),
  written on every start into the 0700 agent folder and loaded from there with `-e` (how, and the
  residual risk, in ADR 0012). Each tool's `execute` forwards the call to Tessera as an
  `extension_ui_request` of method `input` (P `docs/rpc-extension-ui.md`), the existing RPC
  channel, and returns Tessera's answer. The extension holds no logic: Tessera's `agent::Policy`
  decides every call.
- Agent mode's pi child gets, instead of `--no-tools`: `--no-builtin-tools` ("Disable built-in
  tools by default but keep extension/custom tools enabled") and `--tools <the four names>` (an
  allowlist; P `pi --help`, 1.5.2), plus every other ADR 0012 flag (`--no-mcp` included). Switching
  the mode restarts pi with the other flag set.
- pi loads only Tessera's extension. A first registration of a tool name wins in pi
  (`core/extensions/runner.js`), so an allowlist of names alone would let another extension that
  registers `tessera_read_document` first run in its place. Agent mode's child therefore gets
  `--no-extensions` ("Disable extension discovery and built-in extensions (explicit -e paths still
  work)", P `pi --help`, 1.5.2), a cleared environment that keeps only what pi needs (system,
  locale, proxy and certificate variables, provider keys, and the pi variables that only take
  network or behavior away, `PI_OFFLINE` and `PI_SKIP_VERSION_CHECK` (P `main.js:494`,
  `core/model-runtime.js:97`, `utils/version-check.js:37,66`, 1.5.2); every other `PI_*`
  (`PI_TELEMETRY` can also turn telemetry on), `NODE_OPTIONS`, `NODE_PATH`, `BUN_*` and `DYLD_*` is
  dropped, `pi_rpc::child_env`), and
  `PI_CODING_AGENT_DIR` set to Tessera's own `<data>/pi/agent`. Chat mode keeps the user's pi
  setup (ADR 0012).
- pi installs packages before it filters extensions: `ResourceLoader::reload` calls
  `packageManager.resolve()` (P `core/resource-loader.js:383`), which installs every npm or git
  source the `packages` setting declares in the agent folder's `settings.json` and in the
  project's `.pi/settings.json` that is not installed yet (P `core/package-manager.js:732-746`,
  `1113-1176`), and only then does `--no-extensions` drop what loads (`:424`). So at every
  agent start Tessera writes its own `settings.json` into the agent folder by descriptor (the
  old entry removed, the new one created `O_EXCL | O_NOFOLLOW`, 0600), with `"packages": []`
  and nothing else (`pi_rpc::AGENT_SETTINGS`), and checks it again with the extension right
  before spawn. pi finds its agent folder only through `PI_CODING_AGENT_DIR` (P
  `config.js:510-516`), the one `PI_*` variable Tessera sets after clearing the environment, so
  the user's `~/.pi/agent/settings.json` is never read; `--no-approve` makes the project
  untrusted, and an untrusted project's settings load as empty (P `cli/args.js:232`,
  `main.js:651-655`, `core/settings-manager.js:258`). Any setting of pi's own written there
  during a run is replaced at the next start (2026-11-20, final review 2;
  `ai_panel::tests::agent_mode_spawns_pi_with_the_apps_flags_and_cleaned_environment`).
- Agent mode keeps the user's logins. pi has no option or variable for its login file; it is
  always `auth.json` in the agent folder (P `config.js` `getAuthPath`, 1.5.2), and logins (`pi
  login`, OAuth and saved keys) live only there (`models.json` defines providers, not logins). At
  each agent start, Tessera's folder gets `auth.json` as a link to the user's
  (`PI_CODING_AGENT_DIR`, else `~/.pi/agent`; `pi_rpc::user_login`), never a copy. pi supports a
  linked `auth.json` and locks the resolved file (P `core/auth-storage.js`, #11655). The link is
  not read-only: pi updates the file in place when it refreshes a token, as the user's own pi
  does, which keeps one login valid. Nothing else from the user's folder is read. Tessera's agent
  folder is set to 0700 at each start, even when it already existed. Setup never deletes its
  source: when the user's pi folder and Tessera's agent folder are the same folder (device and
  inode), or Tessera's `auth.json` is the user's login file itself rather than a link to it, it
  refuses, leaves the user's file untouched and says why, and agent mode does not start.
- Accepted cost: a provider that exists only through an extension (this profile's
  `pi-claude-auth`) is unavailable in agent mode. Rejected: loading that one extension by path
  (`-e`), since any extension is code inside pi beside document text and could register a
  Tessera tool name first; and copying `auth.json`, which leaves two copies of the secret that
  drift apart when a refresh token rotates.
- pi's stderr and any stdout line that is not JSON reach the log only as a byte count and the
  shape of the first 24 characters as character classes only (`pi_rpc::redact`: letters `x`,
  digits `0`, whitespace `_`, anything else `.`), never as text, punctuation or spacing.
- Refused by Tessera, whatever pi does: any call while the mode is off; a document that is not
  open, or a path; an edit whose text is not found exactly once, and applying a proposal to a
  document changed since; any tool name Tessera did not define (the request is stopped).

### `tessera_find` stays a literal search (2026-11-20)

M3's engine (`npp_regex`, Notepad++'s Boost wrapper) is merged, and `tessera_find` still matches
literal text, one line at a time. The pattern of an agent call is written by the model, from text
that may come from a document, so it is untrusted input to a backtracking engine. Boost's only
brake is its state budget, `max_state_count`, sized from the text up to
`BOOST_REGEX_MAX_STATE_COUNT`, 100,000,000 (`perl_matcher_common.hpp:107-182`, `config.hpp:292`): a catastrophic pattern runs
until that budget is spent and then gives up (`npp_regex::Error::Search`), which on a large
document is seconds of CPU per call, and the model can call again. Offering regexes would need a
step or time budget per call (and per request) that Tessera owns, a cancellation path into the
C++ matcher, and tests for the patterns that blow up; none of that exists, and a literal search
answers what the agent needs to locate text before reading it with `tessera_read_document`.

The user loses nothing: Find, Replace and Find in Files keep Notepad++'s full regex mode
(04-search), run by the user on a pattern the user wrote. Revisit when `npp_regex` has a
cancellable budget of its own.

Rejected: `npp_regex` with Boost's default budget (a model-chosen pattern could keep Tessera busy
for as long as the budget allows, call after call); Rust's `regex` crate (linear time, but its
syntax is not Notepad++'s, so the agent's search would differ from the user's Find).

### Accepted after Codex's final M9 pass (2026-11-19)

- **Chat mode runs the user's installed pi extensions.** Chat mode's pi is the user's pi: it loads
  the extensions the user installed, as the user's own pi does, and they see the prompt text and
  run with pi's permissions (P `dist/core/agent-session.js:1658`). Tools stay off by flag
  (`--no-tools`, `--no-mcp`), so the model can call nothing. This is the user's choice of pi
  setup, not an escalation by Tessera; agent mode, where Tessera grants tools, loads only
  Tessera's extension. ADR 0012 records the same for chat.
- **Retargeting the `auth.json` link.** pi locks the resolved login file and writes through the
  link's path (P `core/auth-storage.js:92,143–148`), so whoever can replace the link, or a
  folder above it, can point a token refresh at another file. That takes write access to a
  folder of the user's own (Tessera's data folder, now 0700, or the user's pi folder), which a
  process of the same user already has; the threat model above gives it no more.

## Spotlight

None by default: opening a file donates nothing. A Tessera-only setting, "Index recent files in
Spotlight" (`UserDefaults` key `TesseraIndexRecentFilesInSpotlight`, MAC-PREF-1), off by default;
when on, it indexes only the path and name of a file the user opened, never its contents. A privacy
decision: document text never leaves the app's own state through the system index.

## Deferred

Nothing now. App Intents (MAC-INT-2) and Quick Look (MAC-QL-1), deferred on 2026-11-19, were
built in the macOS wave (2026-11-21); chapter 12 says what is proved before install. The
Spotlight preference (MAC-SPOT-1) shipped with wave C2 on the Preferences dialog's Tessera page.

## Rejected

- **Tools in pi with Tessera's checks inside the extension.** The model's side would hold the
  policy; a second extension could change it. The host decides.
- **Agent mode through Zed's agent panel and ACP** (ADR 0012, Rejected): it brings Zed's agent stack.
