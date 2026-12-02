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

**Lexilla colours every Notepad++ language; Tessera registers Zed languages with their grammars disabled.**

- **Lexer.** `crates/lexilla` compiles Lexilla 5.5.5 as Notepad++ ships it with `cc`, reduced to the
  81 lexers Notepad++ creates (`_langNameInfoArray`, `ScintillaEditView.cpp:99-204`); every other
  name is refused. Its `IDocument` is Tessera's own port of Scintilla's document (CR, LF and CR LF
  lines, per-line state and levels moved as PerLine moves them), not upstream's `TestDocument`. A
  lexer's styles are byte runs.
  Tessera 0.4.1 checks BASIC and Hollywood classifications, Caml numeric prefixes and Erlang
  numeric accumulators before using them. The existing lexer suite exposed invalid accesses and overflow
  under UndefinedBehaviorSanitizer. Tessera 0.5.1 stops NSIS word classification at the end of
  the document and makes LexAccessor indexing outside the document return NUL.
  `tools/native_sanitizers.sh` runs these crates' tests under AddressSanitizer and
  UndefinedBehaviorSanitizer in every `init.sh`. The [portability ledger](../spec/portability-ledger.csv) records the source exceptions.
- **Seam, no Zed patch.** Each style id is one `HighlightKey::ConsoleAnsiHighlight(style_id)`
  (`editor/src/display_map.rs:164`), set with `Editor::highlight_text_key`
  (`editor/src/editor.rs:9876`). Its only other writer, `debugger_ui`, is not linked. The overlay
  wins over syntax field by field (`display_map.rs:1990-1997`).
- **Windowing.** Highlights are per editor and `DisplayMap::highlight_text` re-sorts its key on
  every call (`display_map.rs:1140`), so each editor holds the visible rows plus a margin,
  refreshed on edit, `EditorEvent::ScrollPositionChanged`, language change and theme change.
- **Built-in languages.** The `languages` crate keeps language names and matchers for settings.
  With `load-grammars` off, `grammars::load_config_for_feature` also drops Zed's comment continuation
  on Enter and its per-language word characters. This follows Notepad++'s Enter and word-movement
  behavior ([EDIT-INDENT-1](../spec/03-editing.md#maintain-indent-edit-indent-1),
  [EDIT-WORD-1](../spec/03-editing.md#word-characters-and-delimiter-selection-edit-word-1)).
  Tessera handles brace matching and advanced indentation, and folding follows indentation.
  The remaining `tree-sitter-json` dependency belongs to Zed's `settings_json` and `migrator` crates.
- **Language identity** is Tessera state in the per-buffer registry, decided by `npp_core`
  (LANG-EXT-1..3, LANG-NAME-1, LANG-HEAD-1, LANG-USER-1). Zed's `Language` is only the mapped
  built-in or Plain Text. Zed re-detects a buffer when it is added, when its path changes and when
  the registry changes (`project/src/lsp_store.rs:5308`, `:5138`, `:5506-5572`); a Plain Text
  buffer is re-detected on every registry change (`:5547-5550`). Tessera registers no language
  after start-up and reasserts its mapping on `BufferEvent::LanguageChanged`.
  `language_selector` is removed.
- **Lexer setup** (keyword-slot remaps, properties, substyles, STYLE-LEX-2..6) is a Rust table in
  `npp_core`, checked against goldens that a recorder dumps from the archived extract
  (`tools/gen_lexer_goldens/oracle/editview`, linked with Lexilla). This is the reversal of ADR
  0009: the extract was C++ that ADR 0011 no longer compiles, and a table with goldens keeps its
  behaviour without it.
- **Themes.** A `stylers.xml` theme's global styles become a `theme::Theme` built in code and
  inserted with `ThemeRegistry::insert_themes` (`theme/src/registry.rs:174`), selected through the
  settings' theme name. Fields: editor foreground and background, active line, line number, indent
  guide, invisibles, wrap guide, bracket background, selection, caret. Default Style sets the
  buffer font. Anchored lexer runs can use their own font family when shaped by the editor.
  Lexer font sizes, fold and bookmark margins, change history and EOL-filled backgrounds are
  kept for round-trip.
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
| `forty_keys_window_within_frame_budget` | pass, optimised (ignored in debug) | Budget: 4.2 ms at the 95th percentile, a quarter of a 60 Hz frame. 1,000,000 lines, 40 keys, 45 visible rows, 40 random scrolls. **Optimised** (2026-11-17, `--release` with thin LTO off and 16 codegen units, so slower than the shipped profile): anchors 0.50-0.53 ms, the 40 `highlight_text_key` calls 0.025 ms, chunking the visible rows 1.7-1.8 ms; p95 2.92 and 2.67 ms in two runs. **Debug**: anchors 7-9 ms, the calls 0.3-0.7 ms, chunking 19-28 ms (0.2-0.3 ms with no highlights); p95 34.6 and 40.3 ms. |

The budget probe's finding: re-sorting is cheap; the cost is in chunking the visible rows through
the overlays (`CustomHighlightsChunks`), which the editor element does on every frame
(`element.rs:3244`), not only after a scroll. Optimised, the whole refresh is under 3 ms at the
95th percentile, so the overlay is kept. If a later Zed bump makes an optimised run miss the
budget, the plan's fallback applies: the semantic-token channel, which needs `editor` vendored.

## The lexer-setup recorder (amended 2026-11-16, M4 ticket 2)

The goldens that check the Rust lexer-setup table come from `tools/gen_lexer_goldens.py
[--check]`.

- **How it builds.** The system `clang++` (Xcode's command line tools; nothing else outside the
  repository) compiles three groups of sources:
  - Tessera's `tools/gen_lexer_goldens/recorder.cpp`;
  - the archived extract with the archived NppCore target's flags (its `Package.swift`, tag
    `v0.5.0`, inlined in the script): `tools/gen_lexer_goldens/oracle/{editview/*.cpp,
    upstream/pugixml/pugixml.cpp, compat/Common.cpp, compat/Win32CodePages.cpp,
    compat/codepages/CodePageTables.cpp}`, kept in 0.6.0 when the rest of `archive/swift/` was
    removed (the files these compile and include, nothing else; `oracle/upstream/SHA256SUMS`);
  - `crates/lexilla`'s Lexilla, document and bridge, with that crate's own `compat/windows.h`.

  Objects and the binary go to `$CARGO_TARGET_DIR/gen_lexer_goldens` (about 7 MB, not a cargo
  target), rebuilt on every run (about 10 s here).
- **What it dumps.** It reads `crates/npp_core/tests/fixtures/npp/langs.model.xml`. For each of its
  96 `<Language>` names it records what `ScintillaEditView::defineDocType` sends, once per styles
  file:
  - `light`: `stylers.model.xml`;
  - `dark`: `themes/DarkModeDefault.xml`;
  - `own`: `stylers.model.xml` with keywords `own_<n>` added to every `<WordsStyle>` that names a
    `keywordClass`.

  Each language gets a new host and a new lexer from `crates/lexilla`'s bridge. The bridge checks
  the lexer name and answers `SCI_ALLOCATESUBSTYLES`; every other message answers 0. A name the
  table does not know stops the run, because `applyLanguage` would fall back to plain text.
  Every message is kept, in order. One file per language goes to
  `crates/npp_core/tests/fixtures/lexer_goldens/<name>.txt` (700 KB in all), with `SHA256SUMS`.
  Two rules keep the files small:
  - a run of style setters on one style is one `STYLE` line;
  - keyword and identifier text becomes its length and a SHA-256 prefix.
- **When it runs.** Only on demand, after a change to the extract, the recorder or the fixtures.
  Never from the app, from cargo or from `init.sh`, since it needs a C++ build. `--check`
  regenerates and compares byte for byte. `lexer_setup_matches_extract_goldens` reads only the
  committed files.
- **Where the extract is not upstream.** Each place carries a marker in
  `editview/ScintillaEditView.cpp`.
  - Two change what is recorded, and the test maps them:
    - `:861`: a face that is not installed, and Courier New, becomes Menlo;
    - `:893`: sizes are ×96/72 and rounded.
  - The rest leave out code that `defineDocType` reaches for none of the 96 languages, or that sends
    no setup message: `:1096-1240` and `:1880-1886` (`setUserLexer`, `setExternalLexer`, `L_USER`);
    `:1816-1827` (isCJK); `:1925-1930` (the code page 437 reload); `:2146-2149` (external lexers);
    `:1701` and `:1746` (redraw); `:2337` (the lexer comes through the host); `:3050-3057`; `:3243`.
  - `setUserLexer` has no golden: it is ported from upstream with hand-derived tests
    (stylers.md, STYLE-LEX-8).

## Consequences

- No Zed source is patched for M4. A Zed bump re-runs the probes; a moved seam fails one.
- Tessera owns the language decision, and Zed's detection is overridden rather than configured.
- Brace matching uses Tessera’s Lexilla styles and matching rules.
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
