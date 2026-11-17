# Command wave (0.4.0, C1 in progress.md)

Goal: perform every Notepad++ v8.9.9 menu command that a Zed action Tessera links already performs
(the **ZED** rows of [map.md](map.md), 58 after C1a), then the **SMALL** rows in Tessera code
(106 after C1a: 56 Edit, 50 in the other menus). The **MILESTONE** and **WINDOWS** rows stay
disabled here; their milestones own them.

## C1a — ZED rows (accepted)

For each **ZED** row, `crates/tessera/src/menus.rs` `zed_action` maps the `IDM_*` name to the
row's Zed action and arguments. Where the row's "Difference" column names a behavior Notepad++
users would notice in the common case (a whole-document scope with no selection, per-line versus
whole-block comments), the row moves to **SMALL** instead of shipping a wrong default: record that
move in map.md with one line of reason.

Acceptance:

- A table-driven GPUI test in `crates/tessera` dispatches, for every row whose effect is text
  (case conversions, line operations, comments, indentation, trimming, sorting, joining,
  duplicating, …), the action `zed_action` returns for its `IDM_*` name to an editor holding a
  given text and selection, and asserts the resulting text. Each case's expected text is written
  from Notepad++'s behavior at the cited `NppCommands.cpp:line`, never derived by calling Zed's
  code. A case fails if `zed_action` stops mapping the command.
- Every other mapped row (bookmarks, close variants, navigation, view toggles) is asserted handled:
  `window.is_action_available` is true in a workspace window with an open editor.
- `TESSERA_UPDATE_COVERAGE=1 … coverage_doc_is_current` regenerates `docs/spec/command-coverage.md`;
  the "Performed" count rises by exactly the rows mapped.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test
  --workspace` pass. No Zed crate is edited; no dependency is added.

## C1b and C1c — SMALL rows

Tessera code under `crates/tessera/src/commands/`, one module per menu (b410b6e). A module lists
the `IDM_*` names it performs in `COMMANDS` and runs them in `run`; `menus.rs` routes there and is
edited by neither worker. C1b owns `edit.rs` (the 56 Edit rows). C1c owns `file.rs`, `search.rs`,
`view.rs`, `window.rs` and `help.rs` (the other 50; the Language menu's web link goes in
`help.rs`).

Rules for every command:

- It does what `NppCommands.cpp` does at the cited line, read in the source, not in the map's
  summary; its doc comment cites that line. On macOS the
  [windows-mapping](../../spec/windows-mapping.md) equivalents apply (Recycle Bin is the Trash,
  Explorer is Finder).
- Text edits go through Zed's `Editor` or `Buffer` APIs as one transaction, so one Undo reverts
  the whole command, as in Notepad++ (`beginUndoAction`/`endUndoAction`).
- A command that writes a file writes through the project's `Fs` (Tessera's `safe_save`), never
  `std::fs`.
- A web page or another application opens only on the user's click (`cx.open_url`,
  `cx.open_with_system`, `cx.reveal_path`), which AGENTS.md's "Local only" rule allows.
- No Zed crate is edited, no dependency is added, no private Zed helper is copied in.
- A row that needs more than its module (a dialog, a new panel, settings Tessera does not have
  yet) moves to MILESTONE in map.md with a one-line reason and the milestone, rather than
  shipping half of it.
- Indentation follows Zed's per-language defaults until M7 reads Notepad++'s tab settings.

Acceptance, per module:

- Each performed command has a GPUI test that fails without it. For a text command: the text and
  selections after it, from a given text and selection, written from Notepad++'s behavior. For the
  others: the observable state after it (tabs and their order, the active item, the clipboard,
  the file on disk, the window's state). One test may cover several commands with a table, as
  `menus::tests::text_commands_edit_as_notepad_plus_plus_does` does.
- Text commands also assert that one Undo restores the text.
- `commands::tests::each_command_is_a_menu_command_owned_by_one_module` passes; the regenerated
  `docs/spec/command-coverage.md` "Performed" count rises by exactly the commands added.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` and
  `cargo test --workspace` pass, and `~/Library/Logs/Zed/telemetry.log` is unchanged by the run
  (every Zed-touching test calls `isolate_zed_folders()` first).
