# M4 plan: languages and styles

Planner seat (Fable 5.2), 2026-11-16, read-only against Zed v1.28.1 (`Z/` =
`~/.cargo/git/checkouts/zed-a70e2ad075855582/e8bc16a/crates/`). Verdict: **experiment first** —
ticket 0's probes, then the golden recorder in ticket 2.

## Objective and acceptance

- Each of the 96 `<Language>` entries in `langs.model.xml` colours a sample in the app.
- The 22 shipped themes and `stylers.model.xml` round-trip: parse, write, parse gives an equal
  model, and an unchanged file is never rewritten.
- The 95 M4 rows of [map.md](../command-wave/map.md) (on `feat/command-wave`) are performed.
- `./init.sh --app` is green and each flow is checked live.

Prerequisites: `feat/m1-encodings` (per-buffer registry) and `feat/command-wave` (`commands/`).

## Chosen approach

**Lexilla colours every Notepad++ language; Zed grammars stay for structure only.** This departs
from the roadmap's "Zed grammars where they exist"; ticket 0 edits that row.

- **Lexer.** A new `crates/lexilla`, modelled on `crates/uchardet`, compiles Lexilla 5.5.5 with
  `cc` from `archive/swift/Sources/NppEngine/lexilla` (128 lexers, including `LexUser.cxx` and the
  search-result lexer). `LexUser.cxx` needs the archived `compat/windows.h` shim.
- **Document shim.** Upstream's `lexilla/test/TestDocument.cxx` vendored unchanged as the
  `IDocument`, plus a small subclass for in-place edits; style runs per byte range.
- **Seam, no Zed patch.** `Editor::highlight_text_key` (`editor/src/editor.rs:9876`) takes one
  style per `HighlightKey`; Tessera uses `HighlightKey::ConsoleAnsiHighlight(style_id)`
  (`display_map.rs:164`), whose only writer `debugger_ui` is not linked. The overlay wins over
  syntax field by field (`display_map.rs:2046-2050`); `HighlightStyle` carries colour, weight,
  italic, background, underline.
- **Windowing.** `DisplayMap::highlight_text` re-sorts on every call (`display_map.rs:1140`) and
  highlights are per editor: each editor gets viewport ranges plus a margin, refreshed on edit,
  `EditorEvent::ScrollPositionChanged`, language or theme change.
- **Built-in grammars.** Zed's 13 keep brackets, indent and outline. Tessera's theme has an empty
  syntax table, so grammars add no colour (`SyntaxTheme` is one global capture table and cannot
  hold per-lexer colours).
- **Language identity** is Tessera state in the per-buffer registry, decided by `npp_core`
  (LANG-EXT-1..3, LANG-NAME-1, LANG-HEAD-1, LANG-USER-1). Zed's `Language` is only the mapped
  built-in or Plain Text. Zed re-detects on add, path change and registry reload
  (`project/src/lsp_store.rs:5308`, `:5138`, `:5506-5572`), so Tessera never registers languages
  after start-up and reasserts its mapping on `LanguageChanged`. `language_selector` is removed.
- **Lexer setup** (keyword-slot remaps, properties, substyles, STYLE-LEX-2..6) becomes a Rust table
  in `npp_core`, checked against goldens dumped from the archived extract
  (`archive/swift/Sources/NppCore/editview`) by a recorder that links Lexilla. ADR 0015 records this
  reversal of ADR 0009.
- **Themes.** `GlobalStyles` map onto a `theme::Theme` built in code (`ThemeRegistry::insert_themes`,
  `theme/src/registry.rs:174`): editor foreground and background, active line, line number, indent
  guide, invisibles, wrap guide, bracket background, selection, caret. The Default Style font
  drives the buffer font.
- **Kept for round-trip, not rendered:** widget styles with no Zed field (fold and bookmark
  margins, change history, marks until M3), EOL-filled backgrounds, per-style fonts. Listed in
  `stylers.md`.
- **XML.** `roxmltree` 0.21.1 (already locked) reads; a hand-written writer follows Notepad++'s
  layout.
- **Comments.** Pure ports of `doBlockComment`, `doStreamComment`, `undoStreamComment`
  (`Notepad_plus.cpp:5529`, `:5836`, `:9008`) with `langs.xml` and UDL symbols.
- **UDL.** `npp_core::udl` parses and writes `userDefineLangs/*.xml`; a port of `setUserLexer`
  (`ScintillaEditView.cpp:1096-1208`) feeds `LexUser`; the editor is a GPUI window after
  `UserDefineDialog.cpp`.
- **Completion.** `APIs/*.xml` feed a `CompletionProvider` (`editor/src/completions.rs:1154`).

## Rejected

- **Per-language mix (built-in grammar, added tree-sitter crates, Lexilla for the rest).**
  Technically open (`register_native_grammars`, `language_registry.rs:540`), but of 74 guessed
  grammar crates 30 do not exist, the rest are not built against the pinned tree-sitter, licences
  are unchecked, several are stale, each needs a `highlights.scm` and a styleID table, and they
  ignore user keyword lists: three colour mechanisms and lossy themes. Strongest alternative.
- **Semantic-token channel.** `HighlightStyleInterner::intern` is `pub(crate)`
  (`display_map.rs:342`) and a custom `SemanticsProvider` still needs an LSP legend: vendoring
  `editor` (191,779 lines). Fallback if ticket 0's budget fails.

## Tickets

Each named test fails before its change. Tickets 1 and 2 are pure and run beside 0; 3 onward wait
for all three.

| # | Slice | Tests that fail first | Map rows |
|---|---|---|---|
| 0 | ADR 0015, ledger rows, chapters `docs/spec/02-formats/{langs,stylers,udl}.md`, roadmap row, probes in `crates/tessera/src/seams.rs` | `overlay_beats_syntax_keeps_bold_italic_bg`, `selection_paints_over_run_background`, `forty_keys_window_within_frame_budget` (1M lines), `zed_redetect_leaves_tessera_language`, `theme_from_struct_applies`, `block_below_caret_renders` | none |
| 1 | `crates/lexilla` (`build.rs`, `SHA256SUMS`, shim) | `vendored_sources_match_sha256sums`, `upstream_examples_match_styled` (upstream `TestLexers.cxx` over the 60 example folders), `incremental_equals_full_relex`, fuzz, 50 MB | none |
| 2 | `npp_core/src/{langs,stylers,lexer_setup}.rs`; `tools/gen_lexer_goldens [--check]`, built first | LANG-01..05 ported, `lexer_setup_matches_extract_goldens` (96 languages, light, dark, own keywords), `every_shipped_theme_round_trips`, blank, malformed, huge | none |
| 3 | Colours: `crates/tessera/src/highlight.rs`, registry field, empty syntax theme, light or dark by appearance | `every_language_colours_its_sample` (all 96), `colours_follow_edit_and_scroll`, `split_panes_both_coloured` | none |
| 4 | Language menu and detection (`zed_language` replaced), status item | `every_idm_lang_sets_language`, `detection_follows_langs_xml`, `menu_pick_survives_save` | 81 `IDM_LANG_*` |
| 5 | Themes: user `stylers.xml`, `themes/`, import | `global_styles_reach_theme`, `import_rejects_blank_malformed_huge` | `IDM_SETTING_IMPORTSTYLETHEMES` |
| 6 | Style Configurator: live preview, save, user extensions and keywords | `configurator_edit_recolours_and_writes` | `IDM_LANGSTYLE_CONFIG_DLG` |
| 7 | Comments: `npp_core/src/comment.rs`, `commands/edit.rs` | fixture table per mode; a language with no line comment | 5 `IDM_EDIT_*COMMENT*` |
| 8 | UDL read and highlight, dynamic list, both shipped Markdown UDLs, folder reveal | `shipped_udls_round_trip`, `md_coloured_by_udl`, `udl_extension_wins` | `IDM_LANG_USER`, `IDM_LANG_OPENUDLDIR` |
| 9 | UDL editor: create, rename, remove, import, export | `created_udl_is_written_and_lexes` | `IDM_LANG_USER_DLG` |
| 10 | `npp_core/src/api.rs`, completion provider, call tips | `api_xml_completes_function`, overload next/previous | 4 `IDM_EDIT_AUTOCOMPLETE`, `FUNCCALLTIP*` |
| 11 | Exit: coverage doc, `./init.sh --app`, live pass per flow | `coverage_doc_is_current` | all 95 performed |

## Red-team (six months on)

1. **The highlight seam** (scrolling a large file; a Zed bump renaming the key or changing paint
   order): every colour lost, or `editor` vendored. Experiment: ticket 0's budget and paint-order
   probes, kept as bump canaries.
2. **Silent drift in the Rust lexer-setup table** (HTML's embedded languages, substyles, a style's
   own keywords): wrong colours nobody reports. Experiment: build the golden recorder before any
   table row.
3. **Dialog scope** (tickets 6 and 9 need colour wells, lists, tabs; Tessera has no form toolkit):
   weeks with a half-built editor. Experiment: ticket 6's smallest path first.

## Decisions taken (main session, 2026-11-16)

- Call tips: try the block-below-caret probe; if it fails, the three call-tip rows stay disabled
  with a recorded reason.
- Run backgrounds: emitted only where they differ from Default Style.
- Round-trip means model equality; byte equality with Notepad++'s writer needs a Windows oracle.
- M4 creates `~/Library/Application Support/Tessera/{userDefineLangs,themes}` ahead of M7.
- `LexUser` and the search-result lexer get Tessera's own fixtures where upstream has none.
- About 80 grammar-less languages have no bracket query; brace-matching commands do nothing there
  (reported, not hidden).
