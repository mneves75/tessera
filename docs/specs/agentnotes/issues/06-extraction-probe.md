# 06 Extraction probe: Document Map and Function List

Status: open
Type: task
Owner: Opus subagent
Blocked by: 02

The work, its pass conditions and its verification are U6 in
[plan.md](../plan.md) ("### U6. Extraction probe: Document Map and Function List").

## Comments

### 2026-11-28: probe result

**Document Map: moved.** `crates/tessera_features/src/document_map.rs` now holds `is_shown` and
`toggle`. Tessera re-exports them from `panels/document_map.rs`, and its DM-1 integration test
stays there. Agents Notes binds `AlternarMapa` to cmd-3 (macOS) and ctrl-3 (Linux). The test
`the_window_keys_reach_the_library_the_agent_and_the_map` in `crates/agentnotes/src/app.rs`
presses the key from a note, then checks that the note's minimap appears and goes away again.
Trait surface: zero methods. The feature reads and writes only `EditorSettings` through
`SettingsStore`.

**Function List: not moved.** It would need a four-method host trait, one method per coupling
in `crates/tessera/src/panels/function_list.rs`, which is 1328 lines:
- show and hide the panel: `super::toggle` / `super::is_shown`;
- the buffer's language: `crate::highlight::document_language`, line 441;
- the parser-rule root: `crate::preferences::Preferences`, lines 749 and 879, plus
  `crate::themes::Themes`;
- the command id: `crate::menus::NppCommand`, test-only.

Moving it would not give Agents Notes an outline. `build_tree` nests only two levels (class to
function), so it cannot represent Markdown headings H1 to H6. `functionList/` also ships no
Markdown rule file and no `overrideMap` entry. A note outline needs its own heading parser over
the buffer. The moved Function List would not provide one, so the move would cost the trait with
nothing in return. Outcome: Function List stays in Tessera. That departs from U6's approach,
which moved both panels and showed both in Agents Notes. It changes two later units:
- **U16:** "the TOC through Function List" becomes a heading outline parsed from the note's
  Markdown in Agents Notes.
- **U15:** compares Find's surface against Document Map's zero methods, without a measured
  Function List trait.

**Owner check:** a live run of cmd-3 / ctrl-3 in the installed Agents Notes, on macOS and on
Linux (Arch/Hyprland).
