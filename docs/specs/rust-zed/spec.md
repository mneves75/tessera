# Rust on Zed — M0 walking skeleton

Status: specified 2026-11-15, under ADR 0011 (Rust on Zed) and ADR 0012 (pi over RPC). Owner's
goal, verbatim: "archive the current version (subfolder); i want to recreate the notepad++ app in
rust, with all notepad++ features but using zed as editor; also integrated with pi.dev to allow
AI calls within the app". The Swift build is in `archive/swift/` and still builds there.

"All Notepad++ features" is the program, not this milestone. It is measured by the command
coverage table (`docs/spec/command-coverage.md`, generated from Notepad++'s main menu) and
delivered milestone by milestone (`docs/spec/15-roadmap.md`). M0 is the smallest app that works
end to end on the new stack; every later milestone adds to a working app.

## Assumptions (taken without asking, under `/goal`)

1. **This run ships M0 as 0.3.0.** M1 onward are re-planned on Zed in the roadmap, not built here.
2. **Same identity.** Bundle id `com.mneves.tessera`, name Tessera, GPL-3. `build.sh` builds the
   `.app` under `~/Library/Developer/Tessera/`; installing it over `~/Applications/Tessera.app`
   (today the Swift 0.2.2 build) is a separate `--install` step this run does not take.
3. **The whole Notepad++ menu is visible.** The menu bar is generated from `Notepad_plus.rc`
   (v8.9.9). A command Tessera does not perform yet is shown disabled; nothing pretends to work.
4. **AI tools are off at M0** (ADR 0012). An agent mode with scoped tools is a later spec, not a
   permanent limit.
5. **Local only.** Nothing reaches the network unless the user sends an AI request, which reaches
   only the provider pi is configured for.
6. **Zed's own defaults where Notepad++ has no rule yet.** Theme, font, tab look and syntax colors
   are Zed's until the milestones that own them (M4 styles, M7 preferences).

## Requirements

**R1 — Launch and open.** `Tessera [file…]` and Finder "Open With" open each file in a tab of one
window; with no argument the window shows one empty untitled document. Zed names it "untitled";
Notepad++'s "new 1" naming (`IDM_FILE_NEW`) is M1's. Zed's state lives only under
`~/Library/Application Support/Tessera/zed/`; the user's own `~/.config/zed` and
`~/Library/Application Support/Zed` are never read or written.

**R2 — Edit with Zed's editor.** Typing, selection, multi-cursor, undo and redo, cut, copy and
paste, find and replace in the document (Zed's buffer search), go to line, split view, tabs.

**R3 — Save never writes in place.** Save and Save As go through `safe_save` (ENC-SAVE-1 steps
1–6, hardening K1–K10, `docs/spec/05-encodings.md`). A save is bound to the file that was opened:
if the path now names another file (K1), the save writes nothing, the document stays dirty and an
error names the path. Every byte the editor sends to disk for a document passes through it.

**R4 — Encoding and line ending are visible and kept.** The status bar shows the document's line
ending and encoding (Zed's indicators). Files whose bytes Zed keeps (E2 table, ADR 0011) save back
byte for byte when unedited. Known gaps owned by M1: CR-only and mixed line endings, NUL-bearing
text.

**R5 — Notepad++ menu bar.** Generated from `PowerEditor/src/Notepad_plus.rc` at v8.9.9, with
Notepad++'s labels (ampersands removed) and its order, under the standard macOS application menu
(MAC-CHROME rules in `12-macos-integration.md`). M0 wires: New, Open, Save, Save As, Save All,
Close, Close All, Exit; Undo, Redo, Cut, Copy, Paste, Delete, Select All; Find, Replace, Go To;
Word Wrap; Zoom In, Zoom Out, Restore Default Zoom; Move to Other View and Clone to Other View;
the EOL Conversion and Encoding commands that Zed's buffer setters cover (not Macintosh CR, an M1
gap); the Language commands for languages Zed has a grammar for; About. A conversion sets the
value and saves the file, as Zed's own selector does; Notepad++ marks the document dirty instead
(an M1 deviation). M0 keeps Zed's macOS key bindings (Replace is ⌥⌘F); Notepad++'s shortcuts
through `windows-mapping.md` are M5's.

**R6 — Ask pi.** *Plugins > AI > Ask pi…* (Tessera's own item) opens the AI panel. The panel takes
an instruction, sends it with the selection (or the whole document when nothing is selected), the
file name and its language to pi over RPC (ADR 0012), streams the answer, and offers *Replace
Selection* (one undoable edit) and *Copy*. *Stop* aborts. Before the first request of a session
the panel states that the text goes to pi's configured provider. If `pi` is not installed, the
panel says so and nothing else happens. pi runs with the login shell's `PATH` (read on the first
request, 10 s at most; ADR 0012), so a pi on nvm's Node starts from Finder too.

**R7 — No unrequested network.** With documents open and no AI request, the process opens no
socket (lsof sampling, as in ADR 0011's evidence). Telemetry, language servers, Prettier, git
integration and edit predictions are off in Tessera's default settings.

## Acceptance

- `./init.sh` passes: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
  `cargo test --workspace`, a release build, the menu table `--check`, and the archived Swift
  build's own `archive/swift/init.sh` when `--archive` is passed.
- `safe_save` tests cover each K item they port (named in the test), against a real temporary
  folder, including the symlink swap of K1 and the ACL of K2.
- `pi_rpc` tests run against a stand-in executable (no network): streaming, the dialog
  cancellation, a malformed line, the child exiting early, abort, shutdown.
- Live, on the built app: open two files, edit, save; the saved bytes match; lsof shows no socket
  for 40 s; a pi request with a stand-in model (or the user's default model) streams into the
  panel and *Replace Selection* undoes in one step.
