# M3 plan: search

Planner seat (Fable 5.2), 2026-11-16, read-only against Zed v1.28.1 (`Z/` =
`~/.cargo/git/checkouts/zed-a70e2ad075855582/e8bc16a/crates/`) and Notepad++ v8.9.9. Normative:
[04-search.md](../../spec/04-search.md). `T` = `rustup run 1.98.1 cargo test`. Verdict:
**experiment first** — ticket 1 settles four seams before anything depends on them.

## Objective and acceptance

Notepad++'s Find, Replace, Mark, Find in Files, results panel and incremental search on
Notepad++'s engine, performing the 42 `MILESTONE M3` rows of
[map.md](../command-wave/map.md). Done when the SRCH fixtures replay green (zero-length,
supplementary, Extended, replace syntax), each naming its provenance; the 42 rows and the 8
migrated rows are performed; `./init.sh --app` passes and each flow is checked live.

## Findings that change the brief

- ADR 0013 is "proposed" and chooses nothing; this plan chooses.
- Chapter 04's Swift extract (`archive/swift/Sources/NppCore/search/`) never existed. The archive has
  only `Editor.regexSearch` over real Scintilla and Boost 1.92.
- `SearchableItem::find_matches` takes `Arc<SearchQuery>` (`Z/workspace/src/searchable.rs:189`), a
  closed enum on `fancy-regex` (`Z/project/src/search.rs:76`). `BufferSearchBar` cannot carry
  another engine without vendoring `project`.
- No Windows oracle exists (M1 decision).

## Decisions

| Decision | Chosen | Strongest rejected |
|---|---|---|
| Regex engine | ADR 0013 option 3, in a new `crates/npp_regex` (ADR 0014's pattern). Notepad++'s `boostregex/` and Scintilla's `UniConversion` stay byte-identical with `SHA256SUMS`. `cc` compiles them against stand-in headers giving `Document` only what the wrapper calls (`CharAt`, `Length`, `NextPosition`, `MovePositionOutsideChar`, `CodePage`, watchers). Replacement is Boost's `format_all` (`BoostRegExSearch.cxx:466–478`); ADR 0013's Rust formatter is dropped. The bridge catches every exception. | `fancy-regex` plus a translator: cannot count UTF-16 units (`^.{2}$` on U+1F600), differs on `(?R)`, fails silently on `\h`. Fallback if the stand-in fails: the archive's headless Scintilla `Document`. |
| Engine state | The wrapper is stateful (empty-match rules read `_lastMatch.isContinuationSearch`, `:296–330`; substitution reads the last match): one search document per buffer (view bytes, buffer version, one handle, watcher notified on edit), one per Find in Files worker. | A fresh document per call: Find Next on `^` never advances. |
| Semantics | `npp_core::search`, pure Rust ports: `convertExtendedToString` (`FindReplaceDlg.cpp:132–255`), `Document::FindText` and `IsWordAt` (`scintilla/src/Document.cxx:2352`, `2282`) with fold tables generated from `CaseConvert.cxx`, `processFindNext/Replace/All/Range`, status texts, Finder text, filters. | Compiling `FindReplaceDlg.cpp`: Win32 dialog code throughout. |
| Coordinates | Search runs on the **Notepad++ view**: text with each break's real bytes from `doc::Format`. `npp_core::doc` gains `view(text, &Format)` with an offset map, and `apply(view edits) -> (LF edits, exceptions)`. A match edge inside CR LF selects the whole break; counts and replaced bytes stay exact. Edits go in one `Buffer::edit` batch (`Z/language/src/buffer.rs:2854`), one Undo. A replacement changing only break bytes dirties through M1's marker transaction. Results apply only if the buffer version is unchanged. | Searching the LF rope with `\r\n` rewritten to `\n`: wrong for regex, for `\r` and for counts. |
| Find UI | Tessera's Find window, `WindowKind::Floating` (`Z/gpui/src/platform.rs:2856`, `Z/gpui_macos/src/window.rs:1047`), tabs Find / Replace / Find in Files / Mark. `BufferSearchBar`, the `search` dependency and `find_opens_a_search_bar_in_every_pane` are removed; Tessera handles `buffer_search::Deploy`. Fallback if menus do not reach the workspace: a dock `Panel` (as `ai_panel.rs`). GPUI has no window alpha: transparency is a recorded exception. | A modal: closes on focus loss. |
| Marks | `HighlightKey` is closed (`Z/editor/src/display_map.rs:164`). A per-buffer registry holds six `text::Anchor` range sets (indicators 31, 25–21), painted on every editor of the buffer with `Editor::highlight_background` (`Z/editor/src/editor.rs:9584`) under `HighlightKey::HighlightsTreeView(n)` (its users `language_tools` and `debugger_ui` are not linked). Bookmark line uses `toggle_bookmark_at_anchor` (`Z/editor/src/bookmarks.rs:142`). Colours from `stylers.model.xml` until M4. | Vendoring `editor` to add a key. |
| Find in Files | Tessera's walker on the background executor (`walkdir`, locked), Notepad++'s filters (`Notepad_plus.cpp:1933–1998`). Open documents are searched from their buffers, the rest through `doc::load`. Replace in Files encodes with `doc::encode`, writes through `safe_save`, skips a load that is not `lossless`. Results: a bottom dock `Panel` with a read-only `Editor` over Finder-format text (`FindReplaceDlg.cpp:5761–5809`). | Zed's project search: closed `SearchQuery`, its own detection, opens every hit file. |
| Incremental | A `ToolbarItemView` per pane (pattern at `Z/search/src/buffer_search.rs:532`), following `FindIncrementDlg` (`:6412–6800`). Top only: `incrementalSearchBarAtTop` is an exception. | Reusing the Find window. |
| Expected values | Each `expected.json` names its provenance: `oracle` (Windows), `local-reference` (the archived build: real Scintilla `Document`, same Boost) or `source-derived`. None comes from the code under test. | Self-generated goldens. |

## Tickets

Tickets 1–3 start now. Tickets 4–11 wait for M1 ticket 5, which must provide `view(buffer)`,
`apply(buffer, view edits)` and an edit notification.

1. **Chapters and seam probes.** ADR 0013 accepted; chapter 04 rewritten (architecture, SRCH-MAC-1,
   token styles, characters in range); ledger rows. `T -p npp_regex`: `adr_0013_table`,
   `three_find_next_on_caret_advance`, `pathological_pattern_returns`,
   `upstream_matches_sha256sums`. `T -p tessera seams`: `borrowed_keys_paint_six_layers`,
   `menu_reaches_workspace_from_find_window`, `edit_batch_is_one_undo`.
2. **Find engine** (`crates/npp_core/src/search/`, fixtures `crates/npp_core/tests/fixtures/search/`):
   SRCH-EXT, NUL, EMPTY, SMP, WORD; `srch_fixtures_replay`.
3. **Replace engine and view**: SRCH-REPL syntax, SRCH-ALL ranges; property test
   `view_edits_encode_to_view_bytes`.
4. **Find tab**: Find Next/Previous, Count, status, history, In selection:
   `find_next_selects_in_crlf_document`, `count_names_scope`, `regex_backward_refused`. Migrates
   FIND, FINDNEXT, FINDPREV, VOLATILE ×2, SETANDFIND ×2.
5. **Replace tab**: `replace_all_is_one_undo`, `replace_cr_saves_lone_lf_byte_exact`,
   `read_only_refused`. Migrates REPLACE.
6. **Mark tab**: SRCH-MARK fixtures. MARK, GONEXTMARKER_DEF, GOPREVMARKER_DEF, MARKEDTOCLIP (4).
7. **Token styles**: `style_all_token_marks_every_view`, `jump_wraps`, `copy_styled_separators`.
   MARKALLEXT1–5, MARKONEEXT1–5, UNMARKALLEXT1–5, CLEARALLMARKS, GONEXTMARKER1–5, GOPREVMARKER1–5,
   STYLE1–5TOCLIP, ALLSTYLESTOCLIP (32).
8. **Results panel** with Find All in current and open documents: `finder_text_matches_format`,
   `enter_opens_hit`. FOCUS_ON_FOUND_RESULTS, GOTONEXTFOUND, GOTOPREVFOUND (3).
9. **Find in Files** with Replace in Files and in open documents: `cp1252_file_is_found`,
   `filters_exclude`, `lossy_file_is_not_rewritten`, `replace_writes_through_safe_save`.
   FINDINFILES.
10. **Incremental bar**: `typing_moves_selection`, `highlight_all_counts`. FINDINCREMENT.
11. **Characters in range**: `non_ascii_range_wraps`. FINDCHARINRANGE.
12. **Exit**: provenance report, view time and memory at 200 MB, coverage regenerated,
    `./init.sh --app`, live pass per flow.

Rows: 4 + 32 + 3 + 1 + 1 + 1 = 42.

## Red-team (six months on)

1. **View and rope drift** (Replace All in a mixed-ending file, an edit during a search): text
   silently corrupted. Experiment: ticket 3's property test before any wiring.
2. **Boost traits differ off Windows** (the Mac build selects `cpp_regex_traits`, Windows
   `w32_regex_traits`, `boost/regex/v5/regex_traits.hpp:29`): `\w`, `[[:alpha:]]`, ignore-case on
   accented or Cyrillic text match differently. Experiment: 20 non-ASCII cases captured once on
   Windows; a mismatch means a custom traits class.
3. **A Zed bump moves a seam** (borrowed highlight keys, floating-window routing): marks vanish or
   menus die. Experiment: ticket 1's probes against the next tag.

## Decisions taken (main session, 2026-11-16)

- No Windows capture is available: M3 exits with `oracle` rows reported unverified, as M1 does.
- Find in Projects tab: disabled until M6. Smart highlighting: M7, with its preference. Typing
  inside a marked range: unverified until an oracle runs.
