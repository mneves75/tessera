# ADR 0011 — Tessera is a Rust app built on Zed's editor and workspace crates

Status: accepted, 2026-11-15 (owner's goal: "recreate the notepad++ app in rust, with all
notepad++ features but using zed as editor"). Supersedes ADR 0001 (Scintilla engine), 0002
(C++ reuse behind a façade), 0003 (SwiftPM), 0004 (Scintilla buffer store), 0005 (Swift codebase)
and the extraction mechanisms of 0007, 0008 and 0009. ADR 0006 (UTF-8 system code page) and
ADR 0010 (no sandbox, hardened runtime) stay. The Swift build was archived in `archive/swift/` (removed in 0.6.0; see tag `v0.5.0`).

## Decision

- **Language and build.** One Cargo workspace at the repository root, edition 2024, toolchain
  pinned to Zed's own (`rust-toolchain.toml`: 1.100.0 at Zed v1.33.0). Cargo runs through rustup
  (`rustup run 1.100.0 cargo …` or the rustup proxy); Homebrew's `cargo` ignores the pin.
- **Zed as a pinned library.** Zed's crates are git dependencies at one tag (`v1.33.0`, commit
  `3b41dc2`), and GPUI at the revision that tag names, locked by `Cargo.lock`. The workspace copies what a git dependency does not inherit:
  Zed's `[patch.crates-io]` entries that are in our graph, its `rustflags`
  (`-C symbol-mangling-version=v0 --cfg tokio_unstable`) and its dev profile. `util` is built with
  `debug-embed`, because Zed's debug builds otherwise read assets from the nearest `.git` at run
  time. Upgrades are deliberate tag bumps.
- **Our own `main`, Zed's workspace.** Tessera does not link the `zed` crate. It initializes the
  subset of Zed it uses (settings, themes, languages with `load-grammars`, project, workspace,
  editor, search and the selectors), the way Zed's own `component_preview` example builds a
  workspace outside `zed`. Panes, tabs, splits, the status bar and the editor are Zed's; the menu
  bar, the Notepad++ commands, status bar items, panels and the AI panel are Tessera's.
  What the `zed` crate would have set up, Tessera sets up itself: Zed's worktree trust store
  with nothing trusted, so a folder's own `.zed/settings.json` waits
  instead of overriding Tessera's settings. Files open as invisible single-file worktrees, which
  need no trust; `.editorconfig` is not trust-gated in Zed and still applies.
- **Local only by default.** The app's HTTP client is `BlockedHttpClient`. Tessera's default
  settings turn off telemetry, language servers, formatters (Prettier), git integration and edit
  predictions; the binary answers Zed's `--printenv` re-invocation as Zed's does. AI goes to pi in a
  child process, only on request (ADR 0012).
- **Local side effects Tessera keeps.** The login-shell environment capture (`--printenv`).
  `git` is not one (removed 2026-11-20, final review 10): Notepad++ has no git features, so
  Tessera turns Zed's git integration off entirely. Zed's git store tracks no repository any
  worktree finds, a file's, a Folder as Workspace root's or an enclosing one
  (`project::git_store::NoRepositories`, set in `confine_folders`; vendored `project`, portability
  ledger; 07-panels, FAW-GIT-1), so no `Repository` is made and no `git` process starts, and a
  repository's configured filter or textconv driver never runs (`a_repository_runs_no_filter_driver`).
  `git.disable_git` alone only hides status and diffs. `GIT_NO_LAZY_FETCH=1` stays set before
  anything else, and in the environment printed for `--printenv`, for any `git` a later Zed path
  might start. Adding a folder starts Zed's worktree scan and file watcher: reads only (the scan
  reads `.git` files to find repositories, and runs nothing).
- **Side effects the user starts (Wave C1, 2026-11-19).** Run › Run... starts a program, or opens
  a document or URL, only when the user presses Run in its dialog or chooses a saved Run command
  from the Run menu or its key; nothing runs at launch, while typing in the dialog, on Save..., or
  on Validate shortcuts.xml. The program starts directly with an argv and no shell, after a
  login-shell `PATH` capture (ADR 0019). A saved macro or Run command, a `shortcuts.xml` write
  and Validate read or create one Keychain item; the launch never does. Writing `shortcuts.xml`
  (Shortcut Mapper, Save Current Recorded Macro, the Run dialog's Save...) and Validate also write
  `config.xml` with the new HMAC, through the settings door; a write happens only while the file
  is trusted, so it never signs another program's edit (SHORT-TRUST-1).
- **Install Command Line Tool (macOS wave, 2026-11-21).** Tessera › Install Command Line Tool…
  creates one symbolic link, `tessera` to the bundle's `tessera-cli`, at the place the user
  picks in its save panel, and only there; an entry already at that place is replaced only after
  the user answers Replace, and a folder never (MAC-CLI-1). Nothing is linked at launch or
  without the panel.
- **App extensions and Services.** The bundle carries a Quick
  Look preview (MAC-QL-1) and an App Intents extension (MAC-INT-1/2), both sandboxed, and declares
  the selected-text and Open File in Tessera services (MAC-SVC-1). Finder-selected local files
  use the existing Open With queue. The system registers them when
  Launch Services registers the installed app; Tessera, `build.sh` and the tests run neither
  `lsregister` nor `pluginkit`. The preview reads only the session file Quick Look hands it.
  Open and New intents use the existing Launch Services and selected-text entry points.
  Sort and Replace All call the same Rust operations as the editor. The front-document
  intents run in the foreground Tessera process after local authentication and share
  its editor and undo transaction. These actions save no file and reach no network.
- **Where state lives.** `~/Library/Application Support/Tessera/` keeps the Notepad++ file tree
  (01-architecture). Zed's own state (its settings file, keymap file, SQLite database, logs) goes in
  `~/Library/Application Support/Tessera/zed/` through `paths::set_custom_data_dir`, called before
  anything reads a Zed path, so the user's own Zed setup is never read or written.
  Tessera stores discarded untitled text in the private `rescued/` settings directory
  (MAC-RESCUE-1) and its app-only preferences in UserDefaults (MAC-PREF-1).
- **Tessera owns the save path.** Zed's `RealFs::save` and `RealFs::write` truncate the target and
  write in place. Tessera gives Zed an `Fs` that delegates to `RealFs` except for those two writes,
  which go to Tessera's writer implementing ENC-SAVE-1 and ENC-EX-3 (atomic, bound to the file
  that was read; the archived build's hardening K1–K10).
- **Notepad++ behavior lives in pure crates.** Formats, text operations and search semantics are
  Rust crates with no Zed dependency, each behavior citing its Notepad++ source as before. C++ from
  Notepad++ is reused only where an ADR decides it (search: ADR 0013).
- **Patching Zed.** Only through a vendored copy of the one crate under `vendor/zed/<crate>` and
  `[patch."https://github.com/zed-industries/zed"]`, with a row in
  `docs/spec/portability-ledger.csv` first. M0 has one: `paths`, so Zed's logs follow Tessera's
  data folder.

## Evidence (spike `.scratch/spike-e1`, 2026-11-15, this Mac: M-series, macOS 27.3, Xcode 27.2)

| Measure | Result |
|---|---|
| First build of a binary using `workspace`, `editor`, `project`, `search`, selectors (debug) | compiled unchanged on the first try; 7 min 11 s cold |
| Incremental build after editing our crate | 13–16 s; ~2 min when a Zed crate's features change |
| Target directory | 7.0 GB after the first build |
| Debug binary | 530 MB (debug info) |
| Memory, two small files open | 180 MB RSS after 50 s |
| Sockets open during the first 40 s (lsof every second, `.rs` and `.json` open) | none |
| Network attempts seen in the log | telemetry (refused by `BlockedHttpClient`), Prettier install through Node (no Node), JSON and Rust language servers (no download directory) |
| Local side effects seen | login-shell environment capture (`zsh -l` re-running the binary with `--printenv`), `git` on the enclosing repository (removed 2026-11-20: no repository is tracked); Tessera later added one of its own, the same capture on the first AI request ([ADR 0012](0012-pi-over-rpc.md)); M5 adds two more, a Run command's child process, started directly with an argv and no shell, when the user runs one (with a login-shell `PATH` capture before each), Terminal opened by `open -a Terminal` from File › Open Containing Folder › cmd or PowerShell (and, since the panels wave, from Folder as Workspace's Open in Terminal, 07-panels FAW-MENU-2, and its Reveal in Finder selecting the entry in Finder, `open -R`, so a package folder is never launched), the saved file opened by `open -a <browser> <file>` from View › View Current File in, with a Launch Services lookup of the three browsers at each menu rebuild, and one Keychain item read or created on the first macro or Run command ([ADR 0019](0019-run-processes-and-keychain-key.md)); Wave A adds a second Tessera process, started by `open -n <bundle> --args` (or the executable itself outside a bundle) from View › Move/Clone Current Document › Move to or Open in New Instance (03-editing VIEW-INST-1); M8 adds each enabled plugin's process, started under `sandbox-exec` when the first window opens, with a login-shell `PATH` capture before it, Plugins Admin's writes to `plugins/Config/tessera-enabled.json`, an enabled plugin's private copy written under `<data>/plugins` (deleted at Disable), and a removed plugin's folder moved to the Trash by descriptor ([ADR 0020](0020-out-of-process-plugins.md)); ACP agents add user-initiated installs via `ScopedHttpClient`, user-initiated sign-in on private `AgentHome` folders, and sandboxed agent child processes (`sandbox-exec` / `bwrap`) over per-run snapshots under `<data>/runs/` ([ADR 0022](0022-acp-agents.md)) |
| Window | tabs, line numbers, folding, split, status bar: Zed's workspace rendered by our binary |
| Upgrade probe: the same spike against `v1.29.1-pre` (next week's release) | compiled unchanged in 2 min 33 s; the target directory grew to 13 GB holding both tags |

E2, unedited files loaded with `worktree::decode_file_text_to_rope` and saved as
`LocalWorktree::write_file` does: LF, CRLF, no final newline, empty, cp1252, Shift_JIS, UTF-8 and
UTF-16 BOMs, BOM-less UTF-16LE and invalid UTF-8 come back byte for byte. Rewritten: mixed line
endings (all become the first one), CR-only files (CR becomes LF) and a lone CR after LF. `a\0b\n`
is detected as UTF-16LE, so it displays wrong even though its bytes survive.

## Rejected

- **Fork Zed (our crates inside Zed's repository).** Full control, but more than a million lines
  in our tree and a weekly upstream merge. The spike showed the workspace runs from outside the
  `zed` crate, so a fork buys nothing yet.
- **GPUI alone with our own editor (or a GPUI component library's editor).** Not "Zed as editor":
  it rewrites what Zed's `editor` already does (multi-cursor, undo, rendering, folding).
- **Keep Scintilla behind a Rust shell.** Contradicts the goal.

## Consequences

- Compatibility gaps found so far, each owned by a milestone: line endings (M1: CR files and mixed
  endings), NUL-bearing text detected as UTF-16 (M1), Notepad++'s 46 code pages against
  `encoding_rs`'s WHATWG set (M1), syntax colors for Notepad++'s ~90 lexers and UDL against Zed's
  ~10 built-in tree-sitter grammars (M4), Boost search syntax (M3, ADR 0013).
- Zed's workspace persists its own state (open tabs, window bounds) in its database under
  `Tessera/zed/`; Notepad++'s `session.xml` remains Tessera's job (M2).
- A clean debug build costs about 7 minutes and 7 GB: build roots stay under
  `~/Library/Developer/Tessera/`, and `cargo clean` runs after each release.
