# Command wave (0.4.0, C1 in progress.md)

Goal: perform every Notepad++ v8.9.9 menu command that a Zed action Tessera links already performs
(the 64 **ZED** rows of [map.md](map.md)), then the 101 **SMALL** rows in Tessera code. The
**MILESTONE** and **WINDOWS** rows stay disabled here; their milestones own them.

## C1a — ZED rows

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

Tessera code for the **SMALL** rows, split by menu so two workers never edit one file:
C1b File, Edit and Search menus in `crates/tessera/src/commands/{file,edit,search}.rs`; C1c View,
Encoding-free Settings/Tools, Window and `?` menus in `crates/tessera/src/commands/{view,tools,window}.rs`.
`menus.rs` only routes `IDM_*` names to them. Each command ships with a test that fails without it
and cites its `NppCommands.cpp` line in a doc comment. Specs for C1b and C1c are written when C1a
is accepted.
