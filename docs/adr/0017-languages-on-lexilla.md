# ADR 0017 — Languages and styles on Lexilla, through a Zed highlight overlay

Status: accepted, 2026-11-16 (M4, ticket 0 of [the M4 plan](../specs/m4-languages/plan.md)).
Reverses [ADR 0009](0009-languages-and-styles-extract.md)'s "extract, do not re-express" for the
lexer setup, and the roadmap's "Zed grammars where they exist".

## Context

Notepad++ v8.9.9 colours 96 languages (`langs.model.xml`) with Lexilla 5.5.5 lexers that
`ScintillaEditView` sets up: `defineDocType` (`ScintillaEditView.cpp:1750`) picks the lexer,
`setLexer` (`:1524`) and `makeStyle` (`:1587`) send keyword sets and styles, `setStyle` (`:896`),
`setSpecialStyle` (`:863`) and the language setters (`:971-1507`) remap keyword slots, set
properties and substyles, and `setUserLexer` (`:1096-1208`) feeds `LexUser`. Themes are
`stylers.xml` files whose global styles `performGlobalStyles` (`:3173`) applies to the widget.

Tessera renders through Zed's `editor` crate (ADR 0011). Zed colours with tree-sitter grammars and
one global `SyntaxTheme` capture table; it has grammars for 13 of the 96 languages, and none of them
reads Notepad++'s user keyword lists. Zed is pinned and is not patched without a ledger row.

## Decision

**Lexilla colours every Notepad++ language; Zed grammars stay for structure only.**

- **Lexer.** `crates/lexilla` compiles Lexilla 5.5.5 as Notepad++ ships it with `cc`, reduced to the
  81 lexers Notepad++ creates (`_langNameInfoArray`, `ScintillaEditView.cpp:99-204`); every other
  name is refused. Its `IDocument` is Tessera's own port of Scintilla's document (CR, LF and CR LF
  lines, per-line state and levels moved as PerLine moves them), not upstream's `TestDocument`. A
  lexer's styles are byte runs.
- **Seam, no Zed patch.** Each style id is one `HighlightKey::ConsoleAnsiHighlight(style_id)`
  (`editor/src/display_map.rs:164`), set with `Editor::highlight_text_key`
  (`editor/src/editor.rs:9876`). Its only other writer, `debugger_ui`, is not linked. The overlay
  wins over syntax field by field (`display_map.rs:1990-1997`).
- **Windowing.** Highlights are per editor and `DisplayMap::highlight_text` re-sorts its key on
  every call (`display_map.rs:1140`), so each editor holds the visible rows plus a margin,
  refreshed on edit, `EditorEvent::ScrollPositionChanged`, language change and theme change.
- **Built-in grammars.** Zed's 13 keep brackets, indentation and outline. Tessera's theme has an
  empty syntax table, so they add no colour.
- **Language identity** is Tessera state in the per-buffer registry, decided by `npp_core`
  (LANG-EXT-1..3, LANG-NAME-1, LANG-HEAD-1, LANG-USER-1). Zed's `Language` is only the mapped
  built-in or Plain Text. Zed re-detects a buffer when it is added, when its path changes and when
  the registry changes (`project/src/lsp_store.rs:5308`, `:5138`, `:5506-5572`); a Plain Text
  buffer is re-detected on every registry change (`:5547-5550`). Tessera registers no language
  after start-up and reasserts its mapping on `BufferEvent::LanguageChanged`.
  `language_selector` is removed.
- **Lexer setup** (keyword-slot remaps, properties, substyles, STYLE-LEX-2..6) is a Rust table in
  `npp_core`, checked against goldens that a recorder dumps from the archived extract
  (`archive/swift/Sources/NppCore/editview`, linked with Lexilla). This is the reversal of ADR
  0009: the extract was C++ that ADR 0011 no longer compiles, and a table with goldens keeps its
  behaviour without it.
- **Themes.** A `stylers.xml` theme's global styles become a `theme::Theme` built in code and
  inserted with `ThemeRegistry::insert_themes` (`theme/src/registry.rs:174`), selected through the
  settings' theme name. Fields: editor foreground and background, active line, line number, indent
  guide, invisibles, wrap guide, bracket background, selection, caret. The Default Style font is
  the buffer font. Styles with no Zed field (fold and bookmark margins, change history,
  EOL-filled backgrounds, per-style fonts) are kept for round-trip, not rendered.
- **Call tips** are a block below the caret's row (`BlockPlacement::Below`). The block's element
  sizes itself.

## Evidence

Ticket 0's probes in `crates/tessera/src/seams.rs` (module `m4` and
`selection_paints_over_run_background`), run on 2026-11-16 against Zed v1.28.1. They stay as
canaries for each Zed bump: a failing probe means a seam moved.

| Probe | Result | What it shows |
|---|---|---|
| `overlay_beats_syntax_keeps_bold_italic_bg` | pass | An overlay's colour, weight, italic and background replace the syntax style's; a field the overlay leaves unset keeps the syntax value. |
| `selection_paints_over_run_background` | pass | Rendered with Metal (`HeadlessAppContext`): the selected row is the run's red darkened by the selection, the unselected row pure red. Zed paints run backgrounds, then selections, then text (`editor/src/element.rs:5952-5955`). |
| `zed_redetect_leaves_tessera_language` | pass | A `.rs` file set to Plain Text is re-detected as Rust on a registry change and on Save As; a `LanguageChanged` subscriber that sets Plain Text back keeps it. |
| `theme_from_struct_applies` | pass | A theme built in code, inserted and named in the settings, becomes the active theme, and its editor background is painted. |
| `block_below_caret_renders` | pass | A block placed below the caret's row is painted one row lower when the caret moves one row down. A child sized `h_full` gets no height and is not painted. |
| `forty_keys_window_within_frame_budget` | **not settled** (ignored) | Budget: 4.2 ms at the 95th percentile, a quarter of a 60 Hz frame. 1,000,000 lines, 40 keys, 45 visible rows, 40 random scrolls, **debug** build: anchors 7-9 ms, the 40 `highlight_text_key` calls 0.3-0.7 ms, chunking the visible rows 19-28 ms (0.2-0.3 ms with no highlights); p95 34.6 and 40.3 ms in two runs. Not yet run optimised. |

The budget probe's finding: re-sorting is cheap; the cost is in chunking the visible rows through
the overlays (`CustomHighlightsChunks`), which the editor element does on every frame
(`element.rs:3244`), not only after a scroll. If an optimised run misses the budget, the plan's
fallback applies: the semantic-token channel, which needs `editor` vendored.

## Consequences

- No Zed source is patched for M4. A Zed bump re-runs the probes; a moved seam fails one.
- Tessera owns the language decision, and Zed's detection is overridden rather than configured.
- About 80 grammar-less languages have no bracket query: brace-matching commands do nothing there.
- The style table must be checked against goldens before any row is trusted (red-team item 2).

## Rejected options

- **Per-language mix** (Zed's grammars, added tree-sitter crates, Lexilla for the rest). Of 74
  candidate grammar crates 30 do not exist, the rest are not built against the pinned tree-sitter,
  each needs a `highlights.scm` and a style table, and none reads user keyword lists: three colour
  mechanisms and lossy themes. Strongest alternative.
- **Semantic-token channel.** `HighlightStyleInterner::intern` is `pub(crate)`
  (`display_map.rs:342`) and a custom `SemanticsProvider` still needs an LSP legend: it means
  vendoring `editor`. Fallback if the frame budget fails.
- **Keeping the C++ extract (ADR 0009).** ADR 0011 compiles no Notepad++ C++ outside a decided
  crate, and the extract depends on Scintilla's view.
