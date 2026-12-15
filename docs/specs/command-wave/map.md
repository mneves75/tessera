# Command wave map

Every `missing` command in `docs/spec/command-coverage.md` (434 of 480), classed for the next command wave. Zed side: tag v1.28.1 (`~/.cargo/git/checkouts/zed-a70e2ad075855582/e8bc16a`). Notepad++ side: v8.9.9, `PowerEditor/src/NppCommands.cpp` line of the `case` that performs the IDM.

Rules:

- **ZED**: an action registered by a crate Tessera links (editor, workspace, search, zed_actions types handled there) does what Notepad++ does in the command's common case. A smaller difference is in the last column.
- When the common case differs (Notepad++ acts on the whole document with no selection, Zed's `manipulate_lines` only on the caret's row), the row is **SMALL**: Tessera fixes the scope, then calls the `pub` `Editor::` function or dispatches the action.
- **SMALL**: under ~40 lines of Tessera code on `pub` Zed/GPUI APIs (no vendored patch). Zed's private helpers (`manipulate_lines`, `manipulate_text`, `bookmarks_in_range`) are not relied on.
- **MILESTONE**: needs a roadmap milestone's chapter or infrastructure (docs/spec/15-roadmap.md). M5 also takes items with no specific milestone, since M5 owns full coverage.
- **WINDOWS**: no macOS meaning as written; the row gives the macOS equivalent or "disable with reason" (docs/spec/windows-mapping.md).
- Precedence when two fit: ZED > SMALL > MILESTONE.

Counts: ZED 46, SMALL 102, MILESTONE 280 (M1 56, M2 10, M3 46, M4 95, M5 55, M6 12, M7 4, M8 2), WINDOWS 6. Total 434.


## ZED

| Menu | Command | IDM | Class | Zed action or how | Notepad++ source (NppCommands.cpp:line) | Difference |
|---|---|---|---|---|---|---|
| File › Open Containing Folder | Explorer | `IDM_FILE_OPEN_FOLDER` | ZED | `editor::RevealInFileManager` | NppCommands.cpp:228 | Finder instead of Explorer; does nothing for an untitled tab, as in Notepad++ |
| File › Close Multiple Documents | Close All but Active Document | `IDM_FILE_CLOSEALL_BUT_CURRENT` | ZED | `workspace::CloseInactiveTabsAndPanes` | NppCommands.cpp:416 | keeps pinned tabs (uses `close_pinned: false`) |
| File › Close Multiple Documents | Close All but Pinned Documents | `IDM_FILE_CLOSEALL_BUT_PINNED` | TESSERA | `commands/close.rs` (VIEW-CLOSE-1) | NppCommands.cpp:421 | — (both views, one question per unpinned tab right to left, as `fileCloseAllGiven`, NppIO.cpp:1383-1458) |
| File › Close Multiple Documents | Close All to the Left | `IDM_FILE_CLOSEALL_TOLEFT` | ZED | `pane::CloseItemsToTheLeft { close_pinned: true }` | NppCommands.cpp:426 | — |
| File › Close Multiple Documents | Close All to the Right | `IDM_FILE_CLOSEALL_TORIGHT` | ZED | `pane::CloseItemsToTheRight { close_pinned: true }` | NppCommands.cpp:431 | — |
| File › Close Multiple Documents | Close All Unchanged | `IDM_FILE_CLOSEALL_UNCHANGED` | ZED | `pane::CloseCleanItems { close_pinned: true }` | NppCommands.cpp:436 | — |
| Edit › Copy to Clipboard | Copy Current Full File path | `IDM_EDIT_FULLPATHTOCLIP` | ZED | `workspace::CopyPath` (handled by Editor::copy_path) | NppCommands.cpp:1510 | untitled tab: Zed copies nothing, Notepad++ copies the tab name |
| Edit › Copy to Clipboard | Copy Current Filename | `IDM_EDIT_FILENAMETOCLIP` | ZED | `editor::CopyFileName` | NppCommands.cpp:1512 | untitled tab: Zed copies nothing, Notepad++ copies the tab name |
| Edit › Auto-Completion | Word Completion | `IDM_EDIT_AUTOCOMPLETE_CURRENTFILE` | ZED | `editor::ShowWordCompletions` | NppCommands.cpp:3878 | Zed's word list and fuzzy ranking differ from Notepad++'s prefix list |
| Edit › On Selection | Open File | `IDM_EDIT_OPENSELECTEDFILETOEDIT` | SMALL | `commands/edit.rs::open_selected_path` | NppCommands.cpp:762 | Moved from ZED: Zed's `editor::OpenSelectedFilename` resolved through `find_file`, which EDIT-URL-1's `NoUrlFinder` turns into nothing, so the command did nothing. Tessera reads the file name at the cursor as Notepad++ does (the selection, or the word under the caret), resolves it against the document's folder, opens only an existing file and shows `FilePathNotFoundWarning` otherwise; Notepad++ launches a second instance, Tessera opens the document in its window |
| Edit | Undo the Latest Added Multi-Select | `IDM_EDIT_MULTISELECTUNDO` | ZED | `editor::UndoSelection` | NppCommands.cpp:2367 | Zed restores the previous selection set, whatever changed it; Notepad++ drops the newest selection |
| Edit › Read-Only in Tessera | Read-Only on Current Document | `IDM_EDIT_TOGGLEREADONLY` | ZED | `workspace::ToggleReadOnlyFile` (handled by Editor::toggle_read_only) | NppCommands.cpp:2282 | a file the OS marks read-only stays read-only (`Capability::ReadOnly`) |
| Search | Go to Matching Brace | `IDM_SEARCH_GOTOMATCHINGBRACE` | ZED | `editor::MoveToEnclosingBracket` | NppCommands.cpp:1943 | needs a grammar's bracket query (nothing in Plain Text); works from anywhere inside a pair, Notepad++ only next to a brace |
| Search | Select All In-between {} [] or () | `IDM_SEARCH_SELECTMATCHINGBRACES` | ZED | `editor::SelectAroundDelimiters` | NppCommands.cpp:1944 | same grammar dependency |
| Search › Bookmark | Toggle Bookmark | `IDM_SEARCH_TOGGLE_BOOKMARK` | ZED | `editor::ToggleBookmark` | NppCommands.cpp:1965 | Zed's BookmarkStore keys bookmarks by path and persists them in its own DB, not session.xml |
| Search › Bookmark | Next Bookmark | `IDM_SEARCH_NEXT_BOOKMARK` | ZED | `editor::GoToNextBookmark` | NppCommands.cpp:1969 | — |
| Search › Bookmark | Previous Bookmark | `IDM_SEARCH_PREV_BOOKMARK` | ZED | `editor::GoToPreviousBookmark` | NppCommands.cpp:1973 | — |
| View › Show Symbol | Show Indent Guide | `IDM_VIEW_INDENT_GUIDE` | ZED | `editor::ToggleIndentGuides` | NppCommands.cpp:2709 | per editor; Notepad++ toggles every view |
| View › Tab | 1st Tab | `IDM_VIEW_TAB1` | ZED | `pane::ActivateItem(0)` | NppCommands.cpp:1327 | — |
| View › Tab | 2nd Tab | `IDM_VIEW_TAB2` | ZED | `pane::ActivateItem(1)` | NppCommands.cpp:1328 | — |
| View › Tab | 3rd Tab | `IDM_VIEW_TAB3` | ZED | `pane::ActivateItem(2)` | NppCommands.cpp:1329 | — |
| View › Tab | 4th Tab | `IDM_VIEW_TAB4` | ZED | `pane::ActivateItem(3)` | NppCommands.cpp:1330 | — |
| View › Tab | 5th Tab | `IDM_VIEW_TAB5` | ZED | `pane::ActivateItem(4)` | NppCommands.cpp:1331 | — |
| View › Tab | 6th Tab | `IDM_VIEW_TAB6` | ZED | `pane::ActivateItem(5)` | NppCommands.cpp:1332 | — |
| View › Tab | 7th Tab | `IDM_VIEW_TAB7` | ZED | `pane::ActivateItem(6)` | NppCommands.cpp:1333 | — |
| View › Tab | 8th Tab | `IDM_VIEW_TAB8` | ZED | `pane::ActivateItem(7)` | NppCommands.cpp:1334 | — |
| View › Tab | 9th Tab | `IDM_VIEW_TAB9` | ZED | `pane::ActivateItem(8)` | NppCommands.cpp:1335 | — |
| View › Tab | First Tab | `IDM_VIEW_TAB_START` | ZED | `pane::ActivateItem(0)` | NppCommands.cpp:1355 | — |
| View › Tab | Last Tab | `IDM_VIEW_TAB_END` | ZED | `pane::ActivateLastItem` | NppCommands.cpp:1356 | — |
| View › Tab | Next Tab | `IDM_VIEW_TAB_NEXT` | ZED | `pane::ActivateNextItem { wrap_around: true }` | NppCommands.cpp:1363 | — |
| View › Tab | Previous Tab | `IDM_VIEW_TAB_PREV` | ZED | `pane::ActivatePreviousItem { wrap_around: true }` | NppCommands.cpp:1378 | — |
| View › Tab | Move Tab Forward | `IDM_VIEW_TAB_MOVEFORWARD` | ZED | `pane::SwapItemRight` | NppCommands.cpp:1393 | — |
| View › Tab | Move Tab Backward | `IDM_VIEW_TAB_MOVEBACKWARD` | ZED | `pane::SwapItemLeft` | NppCommands.cpp:1394 | — |
| View | Focus on Another View | `IDM_VIEW_SWITCHTO_OTHER_VIEW` | ZED | `workspace::ActivateNextPane` | NppCommands.cpp:3563 | cycles every pane; same as Notepad++ with its two views |
| View | Fold All | `IDM_VIEW_FOLDALL` | ZED | `editor::FoldAll` | NppCommands.cpp:2437 | fold ranges come from tree-sitter/indentation, not the lexer's fold levels |
| View | Unfold All | `IDM_VIEW_UNFOLDALL` | ZED | `editor::UnfoldAll` | NppCommands.cpp:2438 | — |
| View | Fold Current Level | `IDM_VIEW_FOLD_CURRENT` | ZED | `editor::Fold` | NppCommands.cpp:2421 | fold ranges from tree-sitter/indentation; ignores the fold-toggle preference |
| View | Unfold Current Level | `IDM_VIEW_UNFOLD_CURRENT` | ZED | `editor::UnfoldLines` | NppCommands.cpp:2422 | same |
| View › Fold Level | 1 | `IDM_VIEW_FOLD_1` | ZED | `editor::FoldAtLevel1` | NppCommands.cpp:2451 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 2 | `IDM_VIEW_FOLD_2` | ZED | `editor::FoldAtLevel2` | NppCommands.cpp:2452 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 3 | `IDM_VIEW_FOLD_3` | ZED | `editor::FoldAtLevel3` | NppCommands.cpp:2453 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 4 | `IDM_VIEW_FOLD_4` | ZED | `editor::FoldAtLevel4` | NppCommands.cpp:2454 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 5 | `IDM_VIEW_FOLD_5` | ZED | `editor::FoldAtLevel5` | NppCommands.cpp:2455 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 6 | `IDM_VIEW_FOLD_6` | ZED | `editor::FoldAtLevel6` | NppCommands.cpp:2456 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 7 | `IDM_VIEW_FOLD_7` | ZED | `editor::FoldAtLevel7` | NppCommands.cpp:2457 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |
| View › Fold Level | 8 | `IDM_VIEW_FOLD_8` | ZED | `editor::FoldAtLevel8` | NppCommands.cpp:2458 | Zed skips a fold that contains a selection; ranges from tree-sitter/indentation |

## SMALL

| Menu | Command | IDM | Class | Zed action or how | Notepad++ source (NppCommands.cpp:line) | Difference |
|---|---|---|---|---|---|---|
| Edit › Indent | Increase Line Indent | `IDM_EDIT_INS_TAB` | SMALL | `editor::Indent` | NppCommands.cpp:2062 | Moved from ZED (C1a): a multi-line selection takes SCI_TAB, whose Document::Indent (scintilla/src/Document.cxx:1913) skips empty lines; Zed indents them, writing trailing spaces into the file. Also: Tessera's settings indent with spaces, Notepad++'s default with a tab (`hard_tabs`) Difference kept: selections an indent makes overlap stay separate in Scintilla (Editor.cxx:4259); Zed cannot hold overlapping selections, so Tessera merges them and the merged range stays main. Zed's input-method path makes new selections in position order (input.rs:3011), so the creation order Scintilla keeps is lost after IME composition |
| Edit › Line Operations | Join Lines | `IDM_EDIT_JOIN_LINES` | SMALL | `editor::JoinLines` | NppCommands.cpp:2135 | Moved from ZED (C1a): SCI_LINESJOIN (scintilla/src/Editor.cxx:1778) keeps the next line's indentation and adds no space after one; Zed drops the indentation and a comment prefix, so joining indented lines differs |
| Edit › Line Operations | Insert Blank Line Above Current | `IDM_EDIT_BLANKLINEABOVECURRENT` | SMALL | `editor::NewlineAbove` | NppCommands.cpp:1084 | Moved from ZED (C1a): in a file with a grammar Zed indents the new line and puts the caret after the indent; Notepad++ inserts a bare EOL with the caret at column 0 |
| Edit › Line Operations | Insert Blank Line Below Current | `IDM_EDIT_BLANKLINEBELOWCURRENT` | SMALL | `editor::NewlineBelow` | NppCommands.cpp:1090 | Moved from ZED (C1a): same as Insert Blank Line Above Current |
| Edit › Convert Case to | UPPERCASE | `IDM_EDIT_UPPERCASE` | SMALL | Tessera `Case::Upper` over each selection (commands/edit.rs) | NppCommands.cpp:2169 | Moved from ZED (C1 review): Zed converts the word at a caret, Notepad++ nothing without a selection (convertSelectedTextTo, ScintillaEditView.cpp:3883); CharUpperW maps one UTF-16 unit to one, so ß stays (Zed gives SS) |
| Edit › Convert Case to | lowercase | `IDM_EDIT_LOWERCASE` | SMALL | Tessera `Case::Lower` over each selection (commands/edit.rs) | NppCommands.cpp:2173 | Moved from ZED (C1 review): same no-selection difference as UPPERCASE |
| Edit › Convert Case to | iNVERT cASE | `IDM_EDIT_INVERTCASE` | SMALL | Tessera `Case::Invert` over each selection (commands/edit.rs) | NppCommands.cpp:2193 | Moved from ZED (C1 review): same no-selection difference as UPPERCASE; a lowercase letter goes up, every other character down (ScintillaEditView.cpp:3824) |
| Edit › Line Operations | Duplicate Current Line | `IDM_EDIT_DUP_LINE` | SMALL | Tessera port of `Editor::Duplicate(true)` (commands/edit.rs) | NppCommands.cpp:2088 | Moved from ZED (C1 review): with a multi-line selection Zed duplicates every spanned line, SCI_LINEDUPLICATE only the caret's (scintilla/src/Editor.cxx:3297); selections move as `SelectionRange::MoveForInsertDelete` moves them |
| Edit › Indent | Decrease Line Indent | `IDM_EDIT_RMV_TAB` | SMALL | Tessera `decrease_indent` (commands/edit.rs): setLineIndent for one caret or a one-line selection, else a port of SCI_BACKTAB | NppCommands.cpp:2063 | Moved from ZED (C1 review): Zed's Outdent snaps to the previous tab stop (6 spaces, tab 4 leave 4); Notepad++ subtracts a tab width (leaves 2, NppCommands.cpp:2080-2083). Also: Tessera's settings indent with spaces, Notepad++'s default with a tab (`hard_tabs`) Difference kept: selections an indent makes overlap stay separate in Scintilla (Editor.cxx:4259); Zed cannot hold overlapping selections, so Tessera merges them and the merged range stays main. Zed's input-method path makes new selections in position order (input.rs:3011), so the creation order Scintilla keeps is lost after IME composition |
| Edit › Line Operations | Move Up Current Line | `IDM_EDIT_LINE_UP` | SMALL | Tessera port of `Editor::MoveSelectedLines(-1)` (commands/edit.rs) | NppCommands.cpp:2149 | Moved from ZED (C1 review): Zed leaves a caret and moves every selection's lines; SCI_MOVESELECTEDLINES (scintilla/src/Editor.cxx:1044-1112) moves the main selection's lines and leaves them selected, the caret at their start |
| Edit › Line Operations | Move Down Current Line | `IDM_EDIT_LINE_DOWN` | SMALL | Tessera port of `Editor::MoveSelectedLines(1)` (commands/edit.rs) | NppCommands.cpp:2153 | Moved from ZED (C1 review): Zed leaves a caret and moves every selection's lines; SCI_MOVESELECTEDLINES (scintilla/src/Editor.cxx:1044-1112) moves the main selection's lines and leaves them selected, the caret at their start |
| File | Open in Default Viewer | `IDM_FILE_OPEN_DEFAULT_VIEWER` | SMALL | `cx.open_with_system(path)` on the active buffer's abs path (`OpenWithSystem` is handled only by project_panel, not linked) | NppCommands.cpp:297 | Performed (C1c). Only a file on disk, as Notepad++ enables it (Notepad_plus.cpp:2795); otherwise nothing |
| File | Reload from Disk | `IDM_FILE_RELOAD` | SMALL | if the buffer is dirty, ask first (Notepad++ `doReload(buf, isDirty)`), then dispatch `editor::ReloadFile` | NppCommands.cpp:362 | Performed (C1c). Only a file on disk (Notepad_plus.cpp:2792); `ReloadFile` alone never asks |
| File | Save a Copy As... | `IDM_FILE_SAVECOPYAS` | SMALL | `prompt_for_new_path`, then write the buffer's text and encoding through the same `safe_save` path as Save; buffer path and dirty state untouched | NppCommands.cpp:453 | Performed (C1c) through M1's document door, `crate::fs::save_copy` (ADR 0018): the buffer encoded as Save encodes it, written through `safe_save`; the document's path, binding, unsaved state and title stay (Buffer.cpp:1706-1710). A path open in another tab is refused and that tab shown (NppIO.cpp:2076); the door refuses any other claim. No "open the copy" checkbox |
| File | Move to Recycle Bin | `IDM_FILE_DELETE` | SMALL | confirm, `Fs::trash(path)`, then close the item (windows-mapping: Recycle Bin → Trash) | NppCommands.cpp:399 | Performed (C1c) through M1's document door, `crate::fs::trash` (ADR 0018; NppIO.cpp:2346-2380): only when the document is the file's sole claimant and the file is still the one it read; then its tabs close in every window. Trash instead of Recycle Bin; unsaved edits are dropped without a question, as `doClose`. A refusal is "Delete File failed" with its reason |
| Edit › Insert | Date Time (short) | `IDM_EDIT_INSERT_DATETIME_SHORT` | SMALL | insert `NSDateFormatter` short date + short time at each caret | NppCommands.cpp:168 | the Region format (`AppleLocale`, as Windows' `LOCALE_NAME_USER_DEFAULT`) through `NSDateFormatter` instead of `GetDateFormatEx` |
| Edit › Insert | Date Time (long) | `IDM_EDIT_INSERT_DATETIME_LONG` | SMALL | as above with long date style | NppCommands.cpp:169 | the Region format, as above |
| Edit › Copy to Clipboard | Copy Current Dir. Path | `IDM_EDIT_CURRENTDIRTOCLIP` | SMALL | write `abs_path.parent()` to the clipboard | NppCommands.cpp:1511 | — |
| Edit › Copy to Clipboard | Copy All Filenames | `IDM_EDIT_COPY_ALL_NAMES` | SMALL | join every open item's file name (tab title for untitled) with EOL, write to clipboard | NppCommands.cpp:1532 | — |
| Edit › Copy to Clipboard | Copy All File Paths | `IDM_EDIT_COPY_ALL_PATHS` | SMALL | same with absolute paths | NppCommands.cpp:1533 | — |
| Edit › Convert Case to | Proper Case | `IDM_EDIT_PROPERCASE_FORCE` | SMALL | port `caseConvertRange` PROPERCASE_FORCE to `npp_core`, apply to selections; `ConvertToTitleCase` re-segments words (convert_case) so it is not used | NppCommands.cpp:2177 | — |
| Edit › Convert Case to | Proper Case (blend) | `IDM_EDIT_PROPERCASE_BLEND` | SMALL | same port, BLEND variant | NppCommands.cpp:2181 | — |
| Edit › Convert Case to | Sentence case | `IDM_EDIT_SENTENCECASE_FORCE` | SMALL | same port; `ConvertToSentenceCase` uses convert_case and rewrites separators | NppCommands.cpp:2185 | — |
| Edit › Convert Case to | Sentence case (blend) | `IDM_EDIT_SENTENCECASE_BLEND` | SMALL | same port, BLEND variant | NppCommands.cpp:2189 | — |
| Edit › Convert Case to | ranDOm CasE | `IDM_EDIT_RANDOMCASE` | SMALL | per letter random upper/lower over each selection | NppCommands.cpp:2197 | — |
| Edit › Line Operations | Remove Duplicate Lines | `IDM_EDIT_REMOVE_ANY_DUP_LINES` | SMALL | if no selection, select all; refuse a one-line selection; then `Editor::unique_lines_case_sensitive` | NppCommands.cpp:2098 | Zed alone acts on the caret's line only |
| Edit › Line Operations | Remove Consecutive Duplicate Lines | `IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES` | SMALL | same scope rule; drop a line equal to the previous one, one transaction | NppCommands.cpp:2092 | — |
| Edit › Line Operations | Remove Empty Lines | `IDM_EDIT_REMOVEEMPTYLINES` | SMALL | whole doc or selected lines: delete lines of length 0, one transaction | NppCommands.cpp:2157 | — |
| Edit › Line Operations | Remove Empty Lines (Containing Blank characters) | `IDM_EDIT_REMOVEEMPTYLINESWITHBLANK` | SMALL | same, lines of only spaces/tabs too | NppCommands.cpp:2163 | — |
| Edit › Line Operations | Reverse Line Order | `IDM_EDIT_SORTLINES_REVERSE_ORDER` | SMALL | scope rule (no selection = whole doc), then `Editor::reverse_lines` | NppCommands.cpp:946 | — |
| Edit › Line Operations | Randomize Line Order | `IDM_EDIT_SORTLINES_RANDOMLY` | SMALL | scope rule, then `Editor::shuffle_lines` | NppCommands.cpp:947 | — |
| Edit › Line Operations | Sort Lines Lexicographically Ascending | `IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING` | SMALL | scope rule, then `Editor::sort_lines_case_sensitive` | NppCommands.cpp:936 | Rust `str` order vs UTF-16 `wstring::compare` (differs only above U+FFFF vs U+E000–U+FFFF); no column-mode key |
| Edit › Line Operations | Sort Lines Lex. Ascending Ignoring Case | `IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING` | SMALL | scope rule, then `Editor::sort_lines_case_insensitive` | NppCommands.cpp:938 | Unicode `to_lowercase` key vs `_wcsicmp` |
| Edit › Line Operations | Sort Lines By Length Ascending | `IDM_EDIT_SORTLINES_LENGTH_ASCENDING` | SMALL | scope rule, then `Editor::sort_lines_by_length` | NppCommands.cpp:948 | Zed counts chars, Notepad++ UTF-16 units; Zed's sort is stable |
| Edit › Line Operations | Sort Lines Lexicographically Descending | `IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING` | SMALL | scope rule; Tessera's own line edit: `sort` then `reverse` of the selected rows (Zed's manipulate_* helpers are private) | NppCommands.cpp:937 | — |
| Edit › Line Operations | Sort Lines Lex. Descending Ignoring Case | `IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING` | SMALL | same helper, case-insensitive key | NppCommands.cpp:939 | — |
| Edit › Line Operations | Sort Lines By Length Descending | `IDM_EDIT_SORTLINES_LENGTH_DESCENDING` | SMALL | same helper, length key descending | NppCommands.cpp:949 | — |
| Edit › Blank Operations | Trim Trailing Space | `IDM_EDIT_TRIMTRAILING` | SMALL | whole doc or selected lines: delete trailing spaces/tabs, one transaction (Zed's trim is a save-time setting, not an action) | NppCommands.cpp:2221 | — |
| Edit › Blank Operations | Trim Leading Space | `IDM_EDIT_TRIMLINEHEAD` | SMALL | same helper, leading blanks | NppCommands.cpp:2231 | — |
| Edit › Blank Operations | Trim Leading and Trailing Space | `IDM_EDIT_TRIM_BOTH` | SMALL | same helper, both ends | NppCommands.cpp:2241 | — |
| Edit › Blank Operations | EOL to Space | `IDM_EDIT_EOL2WS` | SMALL | replace each EOL in scope with one space | NppCommands.cpp:2251 | — |
| Edit › Blank Operations | Trim both and EOL to Space | `IDM_EDIT_TRIMALL` | SMALL | trim both, then EOL to space (Notepad++ order) | NppCommands.cpp:2257 | — |
| Edit › Blank Operations | TAB to Space | `IDM_EDIT_TAB2SW` | SMALL | every tab in scope (not only indentation) to spaces by column; `ConvertIndentationToSpaces` only touches indentation | NppCommands.cpp:2270 | — |
| Edit › Blank Operations | Space to TAB (All) | `IDM_EDIT_SW2TAB_ALL` | SMALL | every run of spaces reaching a tab stop to tabs | NppCommands.cpp:2278 | — |
| Edit › Blank Operations | Space to TAB (Leading) | `IDM_EDIT_SW2TAB_LEADING` | SMALL | scope rule (no selection = whole doc), then `Editor::convert_indentation_to_tabs` | NppCommands.cpp:2274 | — |
| Edit › Paste Special | Paste HTML Content | `IDM_EDIT_PASTE_AS_HTML` | SMALL | read `public.html` from NSPasteboard (objc2, already a dependency) and insert it as text | NppCommands.cpp:896 | — |
| Edit › Paste Special | Paste RTF Content | `IDM_EDIT_PASTE_AS_RTF` | SMALL | read `public.rtf` the same way | NppCommands.cpp:895 | — |
| Edit › On Selection | Open Containing Folder in Explorer | `IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER` | SMALL | resolve the selected path like Notepad++, then `cx.reveal_path` | NppCommands.cpp:761 | — |
| Edit › On Selection | Redact Selection █ (Shift: ●) | `IDM_EDIT_REDACT_SELECTION` | SMALL | replace every char of each selection with █ (● with Shift), one transaction | NppCommands.cpp:711 | — |
| Edit › On Selection | Search on Internet | `IDM_EDIT_SEARCHONINTERNET` | SMALL | `cx.open_url` with the engine URL and the URL-encoded selection (user-requested network) | NppCommands.cpp:845 | — |
| Edit › Multi-select All | Ignore Case & Whole Word | `IDM_EDIT_MULTISELECTALL` | SMALL | Tessera's `multi_select` with search flags 0 (commands/edit.rs): substrings, folded as Scintilla folds (Editor.cxx:740, CaseConvert.cxx) | NppCommands.cpp:2328 | — |
| Edit › Multi-select All | Match Case Only | `IDM_EDIT_MULTISELECTALLMATCHCASE` | SMALL | `SearchableItem::set_select_search_options(case_sensitive)` then `editor::SelectAllMatches` | NppCommands.cpp:2329 | — |
| Edit › Multi-select All | Match Whole Word Only | `IDM_EDIT_MULTISELECTALLWHOLEWORD` | SMALL | same with whole_word | NppCommands.cpp:2330 | Without Match Case text is compared folded as Scintilla folds it (Document.cxx:2428, CaseConvert.cxx; `npp_core::search::folded`), so Straße matches STRASSE |
| Edit › Multi-select All | Match Case & Whole Word | `IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD` | SMALL | same with both | NppCommands.cpp:2331 | — |
| Edit › Multi-select Next | Ignore Case & Whole Word | `IDM_EDIT_MULTISELECTNEXT` | SMALL | same as Multi-select All, adding one match | NppCommands.cpp:2352 | — |
| Edit › Multi-select Next | Match Case Only | `IDM_EDIT_MULTISELECTNEXTMATCHCASE` | SMALL | set options, then `editor::SelectNext { replace_newest: false }` | NppCommands.cpp:2353 | — |
| Edit › Multi-select Next | Match Whole Word Only | `IDM_EDIT_MULTISELECTNEXTWHOLEWORD` | SMALL | same with whole_word | NppCommands.cpp:2354 | Without Match Case text is compared folded as Scintilla folds it (Document.cxx:2428, CaseConvert.cxx; `npp_core::search::folded`), so Straße matches STRASSE |
| Edit › Multi-select Next | Match Case & Whole Word | `IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD` | SMALL | same with both | NppCommands.cpp:2355 | — |
| Edit | Skip Current & Go to Next Multi-select | `IDM_EDIT_MULTISELECTSSKIP` | SMALL | Tessera's `multi_select` Add Next with the last All/Next flags, then drops the selection before the newest | NppCommands.cpp:2375 | — |
| Edit › Read-Only in Tessera | Read-Only for All Documents | `IDM_EDIT_SETREADONLYFORALLDOCS` | SMALL | set every open buffer's capability to `Read` | NppCommands.cpp:2289 | — |
| Edit › Read-Only in Tessera | Clear Read-Only for All Documents | `IDM_EDIT_CLEARREADONLYFORALLDOCS` | SMALL | set every `Read` buffer back to `ReadWrite` | NppCommands.cpp:2295 | — |
| Search | Select and Find Next | `IDM_SEARCH_SETANDFINDNEXT` | MILESTONE M3 | `find_window::set_and_find`: the selection (a caret's word) becomes Find what, searched as Normal with the dialog's other options (was planned as Zed's search bar) | NppCommands.cpp:1636 | — |
| Search | Select and Find Previous | `IDM_SEARCH_SETANDFINDPREV` | MILESTONE M3 | same, up | NppCommands.cpp:1637 | — |
| Search › Bookmark | Clear All Bookmarks | `IDM_SEARCH_CLEAR_BOOKMARKS` | SMALL | toggle off each of `BookmarkStore::bookmarks_for_buffer(active)`; `workspace::ClearBookmarks` clears every file | NppCommands.cpp:1977 | Performed (C1c) |
| Search › Bookmark | Cut Bookmarked Lines | `IDM_SEARCH_CUTMARKEDLINES` | SMALL | rows from `bookmarks_for_buffer`; copy their lines to clipboard and delete them, one transaction | NppCommands.cpp:2388 | Performed (C1c). The clipboard gets the document's own line ending |
| Search › Bookmark | Copy Bookmarked Lines | `IDM_SEARCH_COPYMARKEDLINES` | SMALL | same rows, copy only | NppCommands.cpp:2392 | Performed (C1c). The clipboard gets the document's own line ending |
| Search › Bookmark | Paste to (Replace) Bookmarked Lines | `IDM_SEARCH_PASTEMARKEDLINES` | SMALL | replace the bookmarked lines with clipboard lines | NppCommands.cpp:2396 | Performed (C1c) |
| Search › Bookmark | Remove Bookmarked Lines | `IDM_SEARCH_DELETEMARKEDLINES` | SMALL | delete the bookmarked lines | NppCommands.cpp:2400 | Performed (C1c) |
| Search › Bookmark | Remove Non-Bookmarked Lines | `IDM_SEARCH_DELETEUNMARKEDLINES` | SMALL | delete every other line | NppCommands.cpp:2404 | Performed (C1c) |
| Search › Bookmark | Inverse Bookmarks | `IDM_SEARCH_INVERSEMARKS` | SMALL | toggle a bookmark on every row | NppCommands.cpp:2408 | Performed (C1c). An untitled document has no bookmarks in Zed |
| View | Toggle Full Screen Mode | `IDM_VIEW_FULLSCREENTOGGLE` | SMALL | `window.toggle_fullscreen()` (`zed::ToggleFullScreen` lives in the unlinked zed crate) | NppCommands.cpp:2477 | Performed (C1c): macOS full screen space rather than a borderless maximised window; macOS full screen space rather than a borderless maximised window |
| View › Show Symbol | Show Space and Tab | `IDM_VIEW_TAB_SPACE` | SMALL | toggle the `show_whitespaces` setting (`all` / `none`) in Tessera's settings layer; menu item checked | NppCommands.cpp:2568 | Performed (C1c): `show_whitespaces` `all`/`none` (off is SCWS_INVISIBLE, ScintillaEditView.h:420) in the user settings layer, for the session (M7 persists it); no check mark (menus.rs keeps `checked: false`). Gap: before the first toggle Tessera shows Zed's default `selection`, Notepad++ nothing (the default lives in main.rs's TESSERA_SETTINGS) |
| View › Tab | Move to Start | `IDM_VIEW_GOTO_START` | SMALL | `workspace::move_item(pane, pane, active_id, 0, true, …)` (after the pinned tabs) | NppCommands.cpp:3535 | Performed (C1c): stays inside its pinned or unpinned group (TabBar.cpp:1892) |
| View › Tab | Move to End | `IDM_VIEW_GOTO_END` | SMALL | `workspace::move_item` to the last index | NppCommands.cpp:3539 | Performed (C1c): as Move to Start |
| View › Unfold Level | 1 | `IDM_VIEW_UNFOLD_1` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 1 (`Editor::unfold_ranges`) | NppCommands.cpp:2464 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 2 | `IDM_VIEW_UNFOLD_2` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 2 (`Editor::unfold_ranges`) | NppCommands.cpp:2465 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 3 | `IDM_VIEW_UNFOLD_3` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 3 (`Editor::unfold_ranges`) | NppCommands.cpp:2466 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 4 | `IDM_VIEW_UNFOLD_4` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 4 (`Editor::unfold_ranges`) | NppCommands.cpp:2467 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 5 | `IDM_VIEW_UNFOLD_5` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 5 (`Editor::unfold_ranges`) | NppCommands.cpp:2468 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 6 | `IDM_VIEW_UNFOLD_6` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 6 (`Editor::unfold_ranges`) | NppCommands.cpp:2469 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 7 | `IDM_VIEW_UNFOLD_7` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 7 (`Editor::unfold_ranges`) | NppCommands.cpp:2470 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| View › Unfold Level | 8 | `IDM_VIEW_UNFOLD_8` | SMALL | walk creases like Zed's `fold_at_level` and unfold those at depth 8 (`Editor::unfold_ranges`) | NppCommands.cpp:2471 | Performed (C1c): the creases are walked with every fold opened (Zed reports none on a folded row), then every fold but the expanded ones is put back |
| Language › User Defined Language | Notepad++ User Defined Languages Collection | `IDM_LANG_UDLCOLLECTION_PROJECT_SITE` | SMALL | `cx.open_url` on the UDL collection URL from NppCommands.cpp (user-requested network) | NppCommands.cpp:4031 | Performed (C1c) |
| Window › Sort By | Name A to Z | `IDM_WINDOW_SORT_FN_ASC` | SMALL | stable-sort the active pane's items by file name A→Z, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4128 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Name Z to A | `IDM_WINDOW_SORT_FN_DSC` | SMALL | stable-sort the active pane's items by file name Z→A, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4137 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Path A to Z | `IDM_WINDOW_SORT_FP_ASC` | SMALL | stable-sort the active pane's items by full path A→Z, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4146 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Path Z to A | `IDM_WINDOW_SORT_FP_DSC` | SMALL | stable-sort the active pane's items by full path Z→A, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4155 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Type A to Z | `IDM_WINDOW_SORT_FT_ASC` | SMALL | stable-sort the active pane's items by language name (WindowsDlg.cpp:176 column 2 is the language, not the extension) A→Z, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4164 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Type Z to A | `IDM_WINDOW_SORT_FT_DSC` | SMALL | stable-sort the active pane's items by language name (WindowsDlg.cpp:176 column 2 is the language, not the extension) Z→A, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4173 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Content Length Ascending | `IDM_WINDOW_SORT_FS_ASC` | SMALL | stable-sort the active pane's items by content length ascending, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4182 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first. Gap: Tessera compares the buffer's LF-normalized length, Notepad++ the document's byte length (`docLength`, WindowsDlg.cpp:225-229), so CRLF or non-UTF-8 files can sort differently; M1's document registry closes it |
| Window › Sort By | Content Length Descending | `IDM_WINDOW_SORT_FS_DSC` | SMALL | stable-sort the active pane's items by content length descending, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4191 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first. Gap: Tessera compares the buffer's LF-normalized length, Notepad++ the document's byte length (`docLength`, WindowsDlg.cpp:225-229), so CRLF or non-UTF-8 files can sort differently; M1's document registry closes it |
| Window › Sort By | Modified Time Ascending | `IDM_WINDOW_SORT_FD_ASC` | SMALL | stable-sort the active pane's items by modified time (the buffer's disk mtime) ascending, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4200 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| Window › Sort By | Modified Time Descending | `IDM_WINDOW_SORT_FD_DSC` | SMALL | stable-sort the active pane's items by modified time (the buffer's disk mtime) descending, reorder with `workspace::move_item` (one shared helper for all ten) | NppCommands.cpp:4209 | Performed (C1c): WindowsDlg's comparator (numeric runs, ASCII case folded, ties by full path); the active document stays active (`WDT_SORT` leaves `processed` unset, NppBigSwitch.cpp:4550, so `WDT_ACTIVATE` finds it at its new place); pinned and unpinned tabs sort within their groups, since Zed keeps pinned tabs first |
| ? | Notepad++ Home | `IDM_HOMESWEETHOME` | SMALL | `cx.open_url` with the URL in NppCommands.cpp (user-requested network) | NppCommands.cpp:3787 | Performed (C1c) |
| ? | Notepad++ Project Page | `IDM_PROJECTPAGE` | SMALL | `cx.open_url` (project page) | NppCommands.cpp:3792 | Performed (C1c) |
| ? | Notepad++ Online User Manual | `IDM_ONLINEDOCUMENT` | SMALL | `cx.open_url` (user manual) | NppCommands.cpp:3798 | Performed (C1c) |
| ? | Notepad++ Community (Forum) | `IDM_FORUM` | SMALL | `cx.open_url` (community forum) | NppCommands.cpp:3810 | Performed (C1c) |
| Edit › Line Operations | Sort Lines As Integers Ascending | `IDM_EDIT_SORTLINES_INTEGER_ASCENDING` | SMALL | `npp_core::sort` (IntegerSorter, Sorters.h), ported from M5 | NppCommands.cpp:940 | Performed (0.4.0 correction): several selections are refused (no rectangle); EDIT-SORT-1 |
| Edit › Line Operations | Sort Lines As Decimals (Comma) Ascending | `IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING` | SMALL | `npp_core::sort` (DecimalCommaSorter, Sorters.h), ported from M5 | NppCommands.cpp:942 | Performed (0.4.0 correction): several selections are refused (no rectangle); EDIT-SORT-1 |
| Edit › Line Operations | Sort Lines As Decimals (Dot) Ascending | `IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING` | SMALL | `npp_core::sort` (DecimalDotSorter, Sorters.h), ported from M5 | NppCommands.cpp:944 | Performed (0.4.0 correction): several selections are refused (no rectangle); EDIT-SORT-1 |
| Edit › Line Operations | Sort Lines As Integers Descending | `IDM_EDIT_SORTLINES_INTEGER_DESCENDING` | SMALL | `npp_core::sort` (IntegerSorter, Sorters.h), ported from M5 | NppCommands.cpp:941 | Performed (0.4.0 correction): several selections are refused (no rectangle); EDIT-SORT-1 |
| Edit › Line Operations | Sort Lines As Decimals (Comma) Descending | `IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING` | SMALL | `npp_core::sort` (DecimalCommaSorter, Sorters.h), ported from M5 | NppCommands.cpp:943 | Performed (0.4.0 correction): several selections are refused (no rectangle); EDIT-SORT-1 |
| Edit › Line Operations | Sort Lines As Decimals (Dot) Descending | `IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING` | SMALL | `npp_core::sort` (DecimalDotSorter, Sorters.h), ported from M5 | NppCommands.cpp:945 | Performed (0.4.0 correction): several selections are refused (no rectangle); EDIT-SORT-1 |
| Edit › Line Operations | Split Lines | `IDM_EDIT_SPLIT_LINES` | SMALL | `npp_core::split` (Scintilla `LinesSplit` and `WrapLine`) at `Editor::visible_column_count` | NppCommands.cpp:2104 | Performed (0.4.0 correction): with an edge, the last edge column plus one (`npp_core::split::edge_width`); with EDGE_NONE, the columns Zed lays the text out in (its soft-wrap width, 2 em narrower than the text area); one column per character, a tab to its stop; no break at a lexer style boundary (Tessera has no Scintilla lexer); EDIT-SPLIT-1 |

## MILESTONE

| Menu | Command | IDM | Class | Zed action or how | Notepad++ source (NppCommands.cpp:line) | Difference |
|---|---|---|---|---|---|---|
| View | Always on Top | `IDM_VIEW_ALWAYSONTOP` | MILESTONE M5 | `NSWindow.setLevel(.floating)` via objc2 on the window handle; menu item checked | NppCommands.cpp:2412 | Moved from SMALL (C1c): GPUI v1.28.1 has no window-level call on a platform window, and its test platform could not observe one; the check mark needs per-item menu state in menus.rs (`checked: false` today). No dedicated milestone; M5 owns full coverage. Done in M5 ticket 13 (12-macos-integration.md) |
| View › View Current File in | Firefox | `IDM_VIEW_IN_FIREFOX` | MILESTONE M5 | `open -a Firefox <path>` for a saved file; error prompt when the app is absent | NppCommands.cpp:2499 | Moved from SMALL (C1c): opening a named application spawns `open -a`, a local side effect not among the three opening calls the command-wave spec allows (`open_url`, `open_with_system`, `reveal_path`); it needs an ADR 0011 entry first. M5 (with Run). Done in M5 ticket 9 (09-macros-run-tools.md) |
| View › View Current File in | Chrome | `IDM_VIEW_IN_CHROME` | MILESTONE M5 | `open -a "Google Chrome" <path>` | NppCommands.cpp:2500 | Moved from SMALL (C1c): as View in Firefox. M5. Done in M5 ticket 9 (09-macros-run-tools.md) |
| View › View Current File in | Edge | `IDM_VIEW_IN_EDGE` | MILESTONE M5 | `open -a "Microsoft Edge" <path>` | NppCommands.cpp:2501 | Moved from SMALL (C1c): as View in Firefox. M5. Done in M5 ticket 9 (09-macros-run-tools.md) |
| View › Move/Clone Current Document | Move to New Instance | `IDM_VIEW_GOTO_NEW_INSTANCE` | MILESTONE M5 | open the saved file in a new window (`OpenOptions { open_new_workspace: Some(true) }`), then close its tab here | NppCommands.cpp:3555 | Moved from SMALL (C1c): a second application instance (`docOpenInNewInstance`), which Tessera does not have; a new window is a different command. M5 |
| View › Move/Clone Current Document | Open in New Instance | `IDM_VIEW_LOAD_IN_NEW_INSTANCE` | MILESTONE M5 | same without closing | NppCommands.cpp:3559 | Moved from SMALL (C1c): as Move to New Instance. M5 |
| View | Hide Lines | `IDM_VIEW_HIDELINES` | MILESTONE M5 | expand the selection to whole rows, then `editor::FoldSelectedRanges` | NppCommands.cpp:2758 | Moved from SMALL (C1c): Notepad++ hides lines with its own begin/end markers, independent of folding (ScintillaEditView.cpp:4126: Unfold All leaves them hidden, the margin arrows show them); Zed has only folds. M5. Withdrawn in M5 ticket 13: a fold deletes as a unit (12-macos-integration.md) |
| View | Summary... | `IDM_VIEW_SUMMARY` | MILESTONE M5 | info prompt: path, created/modified dates, chars, words, lines, bytes, selection counts | NppCommands.cpp:2831 | Moved from SMALL (C1c): the Summary dialog (dates, counts, selection counts). M5 |
| Window | Recent Window | `IDM_WINDOW_MRU_FIRST` | MILESTONE M5 | fill the Window menu with the open tabs; each item `pane::ActivateItem(i)` | NppCommands.cpp:4408 | Moved from SMALL (C1c): filling the Window menu with the open documents needs a menu rebuilt on every tab change, in menus.rs. M5 |
| ? | Command Line Arguments... | `IDM_CMDLINEARGUMENTS` | MILESTONE M5 | info prompt listing Tessera's supported command-line arguments | NppCommands.cpp:3804 | Moved from SMALL (C1c): the Command Line Arguments dialog, for arguments Tessera does not parse yet (`-n`, `-l`, `-multiInst`, …). M5. Done in M5 ticket 13 (06-commands.md, CMD-HELP-1) |
| ? | Debug Info... | `IDM_DEBUGINFO` | MILESTONE M5 | info prompt with Tessera version, macOS version, architecture, Zed tag; Copy button | NppCommands.cpp:3735 | Moved from SMALL (C1c): the Debug Info dialog with its Copy button. M5. Done in M5 ticket 13 (06-commands.md, CMD-HELP-1) |
| Edit › EOL Conversion | Macintosh (CR) | `IDM_FORMAT_TOMAC` | MILESTONE M1 | CR-only line endings (`LineEnding` has no CR variant) | NppCommands.cpp:2976 | — |
| Edit › Paste Special | Copy Binary Content | `IDM_EDIT_COPY_BINARY` | MILESTONE M1 | NUL-bearing text on the clipboard with a private pasteboard type | NppCommands.cpp:555 | — |
| Edit › Paste Special | Cut Binary Content | `IDM_EDIT_CUT_BINARY` | MILESTONE M1 | as Copy Binary, then delete | NppCommands.cpp:556 | — |
| Edit › Paste Special | Paste Binary Content | `IDM_EDIT_PASTE_BINARY` | MILESTONE M1 | paste the private type byte-exact | NppCommands.cpp:665 | — |
| Encoding | ANSI | `IDM_FORMAT_ANSI` | MILESTONE M1 | reinterpret as ANSI (ENC-SYS-1) | NppCommands.cpp:2994 | — |
| Encoding | UTF-8 | `IDM_FORMAT_AS_UTF_8` | MILESTONE M1 | reinterpret as UTF-8 | NppCommands.cpp:2998 | — |
| Encoding | UTF-8-BOM | `IDM_FORMAT_UTF_8` | MILESTONE M1 | reinterpret as UTF-8-BOM | NppCommands.cpp:2995 | — |
| Encoding | UTF-16 BE BOM | `IDM_FORMAT_UTF_16BE` | MILESTONE M1 | reinterpret as UTF-16 BE BOM | NppCommands.cpp:2996 | — |
| Encoding | UTF-16 LE BOM | `IDM_FORMAT_UTF_16LE` | MILESTONE M1 | reinterpret as UTF-16 LE BOM | NppCommands.cpp:2997 | — |
| Encoding › Character sets › Arabic | ISO 8859-6 | `IDM_FORMAT_ISO_8859_6` | MILESTONE M1 | reinterpret as ISO 8859-6 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3117 | — |
| Encoding › Character sets › Arabic | OEM 720 | `IDM_FORMAT_DOS_720` | MILESTONE M1 | reinterpret as OEM 720 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3125 | — |
| Encoding › Character sets › Arabic | Windows-1256 | `IDM_FORMAT_WIN_1256` | MILESTONE M1 | reinterpret as Windows-1256 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3109 | — |
| Encoding › Character sets › Baltic | ISO 8859-4 | `IDM_FORMAT_ISO_8859_4` | MILESTONE M1 | reinterpret as ISO 8859-4 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3115 | — |
| Encoding › Character sets › Baltic | ISO 8859-13 | `IDM_FORMAT_ISO_8859_13` | MILESTONE M1 | reinterpret as ISO 8859-13 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3121 | — |
| Encoding › Character sets › Baltic | OEM 775 | `IDM_FORMAT_DOS_775` | MILESTONE M1 | reinterpret as OEM 775 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3127 | — |
| Encoding › Character sets › Baltic | Windows-1257 | `IDM_FORMAT_WIN_1257` | MILESTONE M1 | reinterpret as Windows-1257 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3110 | — |
| Encoding › Character sets › Celtic | ISO 8859-14 | `IDM_FORMAT_ISO_8859_14` | MILESTONE M1 | reinterpret as ISO 8859-14 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3122 | — |
| Encoding › Character sets › Cyrillic | ISO 8859-5 | `IDM_FORMAT_ISO_8859_5` | MILESTONE M1 | reinterpret as ISO 8859-5 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3116 | — |
| Encoding › Character sets › Cyrillic | KOI8-R | `IDM_FORMAT_KOI8R_CYRILLIC` | MILESTONE M1 | reinterpret as KOI8-R (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3148 | — |
| Encoding › Character sets › Cyrillic | KOI8-U | `IDM_FORMAT_KOI8U_CYRILLIC` | MILESTONE M1 | reinterpret as KOI8-U (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3147 | — |
| Encoding › Character sets › Cyrillic | Macintosh | `IDM_FORMAT_MAC_CYRILLIC` | MILESTONE M1 | reinterpret as Macintosh (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3146 | — |
| Encoding › Character sets › Cyrillic | OEM 855 | `IDM_FORMAT_DOS_855` | MILESTONE M1 | reinterpret as OEM 855 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3130 | — |
| Encoding › Character sets › Cyrillic | OEM 866 | `IDM_FORMAT_DOS_866` | MILESTONE M1 | reinterpret as OEM 866 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3138 | — |
| Encoding › Character sets › Cyrillic | Windows-1251 | `IDM_FORMAT_WIN_1251` | MILESTONE M1 | reinterpret as Windows-1251 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3104 | — |
| Encoding › Character sets › Central European | OEM 852 | `IDM_FORMAT_DOS_852` | MILESTONE M1 | reinterpret as OEM 852 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3129 | — |
| Encoding › Character sets › Central European | Windows-1250 | `IDM_FORMAT_WIN_1250` | MILESTONE M1 | reinterpret as Windows-1250 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3103 | — |
| Encoding › Character sets › Chinese | Big5 (Traditional) | `IDM_FORMAT_BIG5` | MILESTONE M1 | reinterpret as Big5 (Traditional) (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3140 | — |
| Encoding › Character sets › Chinese | GB2312 (Simplified) | `IDM_FORMAT_GB2312` | MILESTONE M1 | reinterpret as GB2312 (Simplified) (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3141 | — |
| Encoding › Character sets › Eastern European | ISO 8859-2 | `IDM_FORMAT_ISO_8859_2` | MILESTONE M1 | reinterpret as ISO 8859-2 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3113 | — |
| Encoding › Character sets › Greek | ISO 8859-7 | `IDM_FORMAT_ISO_8859_7` | MILESTONE M1 | reinterpret as ISO 8859-7 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3118 | — |
| Encoding › Character sets › Greek | OEM 737 | `IDM_FORMAT_DOS_737` | MILESTONE M1 | reinterpret as OEM 737 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3126 | — |
| Encoding › Character sets › Greek | OEM 869 | `IDM_FORMAT_DOS_869` | MILESTONE M1 | reinterpret as OEM 869 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3139 | — |
| Encoding › Character sets › Greek | Windows-1253 | `IDM_FORMAT_WIN_1253` | MILESTONE M1 | reinterpret as Windows-1253 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3106 | — |
| Encoding › Character sets › Hebrew | ISO 8859-8 | `IDM_FORMAT_ISO_8859_8` | MILESTONE M1 | reinterpret as ISO 8859-8 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3119 | — |
| Encoding › Character sets › Hebrew | OEM 862 | `IDM_FORMAT_DOS_862` | MILESTONE M1 | reinterpret as OEM 862 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3135 | — |
| Encoding › Character sets › Hebrew | Windows-1255 | `IDM_FORMAT_WIN_1255` | MILESTONE M1 | reinterpret as Windows-1255 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3108 | — |
| Encoding › Character sets › Japanese | Shift-JIS | `IDM_FORMAT_SHIFT_JIS` | MILESTONE M1 | reinterpret as Shift-JIS (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3142 | — |
| Encoding › Character sets › Korean | Windows 949 | `IDM_FORMAT_KOREAN_WIN` | MILESTONE M1 | reinterpret as Windows 949 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3143 | — |
| Encoding › Character sets › Korean | EUC-KR | `IDM_FORMAT_EUC_KR` | MILESTONE M1 | reinterpret as EUC-KR (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3144 | — |
| Encoding › Character sets › North European | OEM 861 : Icelandic | `IDM_FORMAT_DOS_861` | MILESTONE M1 | reinterpret as OEM 861 : Icelandic (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3134 | — |
| Encoding › Character sets › North European | OEM 865 : Nordic | `IDM_FORMAT_DOS_865` | MILESTONE M1 | reinterpret as OEM 865 : Nordic (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3137 | — |
| Encoding › Character sets › Thai | TIS-620 | `IDM_FORMAT_TIS_620` | MILESTONE M1 | reinterpret as TIS-620 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3145 | — |
| Encoding › Character sets › Turkish | ISO 8859-3 | `IDM_FORMAT_ISO_8859_3` | MILESTONE M1 | reinterpret as ISO 8859-3 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3114 | — |
| Encoding › Character sets › Turkish | ISO 8859-9 | `IDM_FORMAT_ISO_8859_9` | MILESTONE M1 | reinterpret as ISO 8859-9 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3120 | — |
| Encoding › Character sets › Turkish | OEM 857 | `IDM_FORMAT_DOS_857` | MILESTONE M1 | reinterpret as OEM 857 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3131 | — |
| Encoding › Character sets › Turkish | Windows-1254 | `IDM_FORMAT_WIN_1254` | MILESTONE M1 | reinterpret as Windows-1254 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3107 | — |
| Encoding › Character sets › Western European | ISO 8859-1 | `IDM_FORMAT_ISO_8859_1` | MILESTONE M1 | reinterpret as ISO 8859-1 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3112 | — |
| Encoding › Character sets › Western European | ISO 8859-15 | `IDM_FORMAT_ISO_8859_15` | MILESTONE M1 | reinterpret as ISO 8859-15 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3123 | — |
| Encoding › Character sets › Western European | OEM 850 | `IDM_FORMAT_DOS_850` | MILESTONE M1 | reinterpret as OEM 850 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3128 | — |
| Encoding › Character sets › Western European | OEM 858 | `IDM_FORMAT_DOS_858` | MILESTONE M1 | reinterpret as OEM 858 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3132 | — |
| Encoding › Character sets › Western European | OEM 860 : Portuguese | `IDM_FORMAT_DOS_860` | MILESTONE M1 | reinterpret as OEM 860 : Portuguese (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3133 | — |
| Encoding › Character sets › Western European | OEM 863 : French | `IDM_FORMAT_DOS_863` | MILESTONE M1 | reinterpret as OEM 863 : French (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3136 | — |
| Encoding › Character sets › Western European | OEM-US : CP437 | `IDM_FORMAT_DOS_437` | MILESTONE M1 | reinterpret as OEM-US : CP437 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3124 | — |
| Encoding › Character sets › Western European | Windows-1252 | `IDM_FORMAT_WIN_1252` | MILESTONE M1 | reinterpret as Windows-1252 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3105 | — |
| Encoding › Character sets › Vietnamese | Windows-1258 | `IDM_FORMAT_WIN_1258` | MILESTONE M1 | reinterpret as Windows-1258 (ENC-CP-1 table + round-trip fixture) | NppCommands.cpp:3111 | — |
| Encoding | Convert to ANSI | `IDM_FORMAT_CONV2_ANSI` | MILESTONE M1 | convert to the ANSI code page (ENC-SYS-1) | NppCommands.cpp:3203 | — |
| File | Rename... | `IDM_FILE_RENAME` | MILESTONE M2 | rename on disk plus the buffer's file identity, and an untitled tab's name (03-editing, session) | NppCommands.cpp:404 | — |
| File | Load Session... | `IDM_FILE_LOADSESSION` | MILESTONE M2 | `session.xml` reader | NppCommands.cpp:457 | — |
| File | Save Session... | `IDM_FILE_SAVESESSION` | MILESTONE M2 | `session.xml` writer | NppCommands.cpp:461 | — |
| Search › Change History | Go to Next Change | `IDM_SEARCH_CHANGED_NEXT` | MILESTONE M2 | Notepad++ change history (modified since load); `editor::GoToNextChange` walks the edit-position list instead | NppCommands.cpp:1982 | — |
| Search › Change History | Go to Previous Change | `IDM_SEARCH_CHANGED_PREV` | MILESTONE M2 | change history | NppCommands.cpp:1981 | — |
| Search › Change History | Clear Change History | `IDM_SEARCH_CLEAR_CHANGE_HISTORY` | MILESTONE M2 | change history | NppCommands.cpp:1986 | — |
| View › Zoom | Synchronize Across Views | `IDM_VIEW_ZOOM_SYNC` | MILESTONE M2 | main/sub view zoom semantics (Zed's buffer font size is already global) | NppCommands.cpp:2781 | — |
| View | Synchronize Vertical Scrolling | `IDM_VIEW_SYNSCROLLV` | MILESTONE M2 | main/sub view synchronized scrolling | NppCommands.cpp:2792 | — |
| View | Synchronize Horizontal Scrolling | `IDM_VIEW_SYNSCROLLH` | MILESTONE M2 | main/sub view synchronized scrolling | NppCommands.cpp:2810 | — |
| View | Monitoring (tail -f) | `IDM_VIEW_MONITORING` | MILESTONE M2 | VIEW-EXT-1 external changes: reload on change, read-only, scroll to end | NppCommands.cpp:2908 | — |
| Search | Find (Volatile) Next | `IDM_SEARCH_VOLATILE_FINDNEXT` | MILESTONE M3 | `find::volatile` on the Notepad++ view (was `editor::FindNextMatch`, which searches the LF text with Zed's case setting) | NppCommands.cpp:1693 | — |
| Search | Find (Volatile) Previous | `IDM_SEARCH_VOLATILE_FINDPREV` | MILESTONE M3 | same, up | NppCommands.cpp:1694 | — |
| Search | Find in Files... | `IDM_SEARCH_FINDINFILES` | MILESTONE M3 | Find in Files | NppCommands.cpp:1578 | — |
| Search | Incremental Search | `IDM_SEARCH_FINDINCREMENT` | MILESTONE M3 | incremental search bar | NppCommands.cpp:1584 | — |
| Search | Search Results Window | `IDM_FOCUS_ON_FOUND_RESULTS` | MILESTONE M3 | search results panel | NppCommands.cpp:1683 | — |
| Search | Next Search Result | `IDM_SEARCH_GOTONEXTFOUND` | MILESTONE M3 | search results navigation | NppCommands.cpp:1671 | — |
| Search | Previous Search Result | `IDM_SEARCH_GOTOPREVFOUND` | MILESTONE M3 | search results navigation | NppCommands.cpp:1677 | — |
| Search | Mark... | `IDM_SEARCH_MARK` | MILESTONE M3 | Mark tab of Find dialog | NppCommands.cpp:1558 | — |
| Search › Style All Occurrences of Token | Using 1st Style | `IDM_SEARCH_MARKALLEXT1` | MILESTONE M3 | token style 1 (highlight layer + stylers.xml colour) | NppCommands.cpp:1721 | — |
| Search › Style All Occurrences of Token | Using 2nd Style | `IDM_SEARCH_MARKALLEXT2` | MILESTONE M3 | token style 2 (highlight layer + stylers.xml colour) | NppCommands.cpp:1722 | — |
| Search › Style All Occurrences of Token | Using 3rd Style | `IDM_SEARCH_MARKALLEXT3` | MILESTONE M3 | token style 3 (highlight layer + stylers.xml colour) | NppCommands.cpp:1723 | — |
| Search › Style All Occurrences of Token | Using 4th Style | `IDM_SEARCH_MARKALLEXT4` | MILESTONE M3 | token style 4 (highlight layer + stylers.xml colour) | NppCommands.cpp:1724 | — |
| Search › Style All Occurrences of Token | Using 5th Style | `IDM_SEARCH_MARKALLEXT5` | MILESTONE M3 | token style 5 (highlight layer + stylers.xml colour) | NppCommands.cpp:1725 | — |
| Search › Style One Token | Using 1st Style | `IDM_SEARCH_MARKONEEXT1` | MILESTONE M3 | token style 1, one occurrence | NppCommands.cpp:1748 | — |
| Search › Style One Token | Using 2nd Style | `IDM_SEARCH_MARKONEEXT2` | MILESTONE M3 | token style 2, one occurrence | NppCommands.cpp:1749 | — |
| Search › Style One Token | Using 3rd Style | `IDM_SEARCH_MARKONEEXT3` | MILESTONE M3 | token style 3, one occurrence | NppCommands.cpp:1750 | — |
| Search › Style One Token | Using 4th Style | `IDM_SEARCH_MARKONEEXT4` | MILESTONE M3 | token style 4, one occurrence | NppCommands.cpp:1751 | — |
| Search › Style One Token | Using 5th Style | `IDM_SEARCH_MARKONEEXT5` | MILESTONE M3 | token style 5, one occurrence | NppCommands.cpp:1752 | — |
| Search › Clear Style | Clear 1st Style | `IDM_SEARCH_UNMARKALLEXT1` | MILESTONE M3 | clear token style 1 | NppCommands.cpp:1781 | — |
| Search › Clear Style | Clear 2nd Style | `IDM_SEARCH_UNMARKALLEXT2` | MILESTONE M3 | clear token style 2 | NppCommands.cpp:1782 | — |
| Search › Clear Style | Clear 3rd Style | `IDM_SEARCH_UNMARKALLEXT3` | MILESTONE M3 | clear token style 3 | NppCommands.cpp:1783 | — |
| Search › Clear Style | Clear 4th Style | `IDM_SEARCH_UNMARKALLEXT4` | MILESTONE M3 | clear token style 4 | NppCommands.cpp:1784 | — |
| Search › Clear Style | Clear 5th Style | `IDM_SEARCH_UNMARKALLEXT5` | MILESTONE M3 | clear token style 5 | NppCommands.cpp:1785 | — |
| Search › Clear Style | Clear all Styles | `IDM_SEARCH_CLEARALLMARKS` | MILESTONE M3 | clear all token styles | NppCommands.cpp:1853 | — |
| Search › Jump Up | 1st Style | `IDM_SEARCH_GOPREVMARKER1` | MILESTONE M3 | jump to previous style-1 range | NppCommands.cpp:1828 | — |
| Search › Jump Up | 2nd Style | `IDM_SEARCH_GOPREVMARKER2` | MILESTONE M3 | jump to previous style-2 range | NppCommands.cpp:1829 | — |
| Search › Jump Up | 3rd Style | `IDM_SEARCH_GOPREVMARKER3` | MILESTONE M3 | jump to previous style-3 range | NppCommands.cpp:1830 | — |
| Search › Jump Up | 4th Style | `IDM_SEARCH_GOPREVMARKER4` | MILESTONE M3 | jump to previous style-4 range | NppCommands.cpp:1831 | — |
| Search › Jump Up | 5th Style | `IDM_SEARCH_GOPREVMARKER5` | MILESTONE M3 | jump to previous style-5 range | NppCommands.cpp:1832 | — |
| Search › Jump Up | Find Mark Style | `IDM_SEARCH_GOPREVMARKER_DEF` | MILESTONE M3 | jump to previous Find Mark range | NppCommands.cpp:1833 | — |
| Search › Jump Down | 1st Style | `IDM_SEARCH_GONEXTMARKER1` | MILESTONE M3 | jump to next style-1 range | NppCommands.cpp:1803 | — |
| Search › Jump Down | 2nd Style | `IDM_SEARCH_GONEXTMARKER2` | MILESTONE M3 | jump to next style-2 range | NppCommands.cpp:1804 | — |
| Search › Jump Down | 3rd Style | `IDM_SEARCH_GONEXTMARKER3` | MILESTONE M3 | jump to next style-3 range | NppCommands.cpp:1805 | — |
| Search › Jump Down | 4th Style | `IDM_SEARCH_GONEXTMARKER4` | MILESTONE M3 | jump to next style-4 range | NppCommands.cpp:1806 | — |
| Search › Jump Down | 5th Style | `IDM_SEARCH_GONEXTMARKER5` | MILESTONE M3 | jump to next style-5 range | NppCommands.cpp:1807 | — |
| Search › Jump Down | Find Mark Style | `IDM_SEARCH_GONEXTMARKER_DEF` | MILESTONE M3 | jump to next Find Mark range | NppCommands.cpp:1808 | — |
| Search › Copy Styled Text | 1st Style | `IDM_SEARCH_STYLE1TOCLIP` | MILESTONE M3 | copy style-1 text | NppCommands.cpp:1863 | — |
| Search › Copy Styled Text | 2nd Style | `IDM_SEARCH_STYLE2TOCLIP` | MILESTONE M3 | copy style-2 text | NppCommands.cpp:1868 | — |
| Search › Copy Styled Text | 3rd Style | `IDM_SEARCH_STYLE3TOCLIP` | MILESTONE M3 | copy style-3 text | NppCommands.cpp:1873 | — |
| Search › Copy Styled Text | 4th Style | `IDM_SEARCH_STYLE4TOCLIP` | MILESTONE M3 | copy style-4 text | NppCommands.cpp:1878 | — |
| Search › Copy Styled Text | 5th Style | `IDM_SEARCH_STYLE5TOCLIP` | MILESTONE M3 | copy style-5 text | NppCommands.cpp:1883 | — |
| Search › Copy Styled Text | All Styles | `IDM_SEARCH_ALLSTYLESTOCLIP` | MILESTONE M3 | copy all styled text | NppCommands.cpp:1888 | — |
| Search › Copy Styled Text | Find Mark Style | `IDM_SEARCH_MARKEDTOCLIP` | MILESTONE M3 | copy Find Mark text | NppCommands.cpp:1893 | — |
| Search | Find characters in range... | `IDM_SEARCH_FINDCHARINRANGE` | MILESTONE M3 | Find Characters in Range dialog | NppCommands.cpp:1908 | — |
| Edit › Auto-Completion | Function Completion | `IDM_EDIT_AUTOCOMPLETE` | MILESTONE M4 | completion source from `autoCompletion/<lang>.xml` API files | NppCommands.cpp:3874 | — |
| Edit › Auto-Completion | Function Parameters Hint | `IDM_EDIT_FUNCCALLTIP` | MILESTONE M4 | call tips from `autoCompletion/<lang>.xml` (`ShowSignatureHelp` needs a language server) | NppCommands.cpp:3886 | — |
| Edit › Auto-Completion | Function Parameters Previous Hint | `IDM_EDIT_FUNCCALLTIP_PREVIOUS` | MILESTONE M4 | call-tip overload navigation | NppCommands.cpp:3890 | — |
| Edit › Auto-Completion | Function Parameters Next Hint | `IDM_EDIT_FUNCCALLTIP_NEXT` | MILESTONE M4 | call-tip overload navigation | NppCommands.cpp:3894 | — |
| Language › A | ActionScript | `IDM_LANG_FLASH` | MILESTONE M4 | ActionScript: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3944 | — |
| Language › A | Ada | `IDM_LANG_ADA` | MILESTONE M4 | Ada: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3958 | — |
| Language › A | ASN.1 | `IDM_LANG_ASN1` | MILESTONE M4 | ASN.1: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3978 | — |
| Language › A | ASP | `IDM_LANG_ASP` | MILESTONE M4 | ASP: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3924 | — |
| Language › A | Assembly | `IDM_LANG_ASM` | MILESTONE M4 | Assembly: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3949 | — |
| Language › A | AutoIt | `IDM_LANG_AU3` | MILESTONE M4 | AutoIt: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3962 | — |
| Language › A | AviSynth | `IDM_LANG_AVS` | MILESTONE M4 | AviSynth: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3979 | — |
| Language › B | BaanC | `IDM_LANG_BAANC` | MILESTONE M4 | BaanC: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3973 | — |
| Language › B | Batch | `IDM_LANG_BATCH` | MILESTONE M4 | Batch: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3930 | — |
| Language › B | Blitzbasic | `IDM_LANG_BLITZBASIC` | MILESTONE M4 | Blitzbasic: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3980 | — |
| Language › C | C# | `IDM_LANG_CS` | MILESTONE M4 | C#: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3917 | — |
| Language › C | Caml | `IDM_LANG_CAML` | MILESTONE M4 | Caml: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3957 | — |
| Language › C | CMake | `IDM_LANG_CMAKE` | MILESTONE M4 | CMake: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3964 | — |
| Language › C | COBOL | `IDM_LANG_COBOL` | MILESTONE M4 | COBOL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3966 | — |
| Language › C | CSound | `IDM_LANG_CSOUND` | MILESTONE M4 | CSound: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3983 | — |
| Language › C | CoffeeScript | `IDM_LANG_COFFEESCRIPT` | MILESTONE M4 | CoffeeScript: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3972 | — |
| Language › D | D | `IDM_LANG_D` | MILESTONE M4 | D: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3967 | — |
| Language › E | Erlang | `IDM_LANG_ERLANG` | MILESTONE M4 | Erlang: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3984 | — |
| Language › E | ErrorList | `IDM_LANG_ERRORLIST` | MILESTONE M4 | ErrorList: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4005 | — |
| Language › E | Escape Sequence (ANSI) | `IDM_LANG_ESCSEQ` | MILESTONE M4 | Escape Sequence (ANSI): grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4006 | — |
| Language › E | ESCRIPT | `IDM_LANG_ESCRIPT` | MILESTONE M4 | ESCRIPT: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3985 | — |
| Language › F | Forth | `IDM_LANG_FORTH` | MILESTONE M4 | Forth: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3986 | — |
| Language › F | Fortran (free form) | `IDM_LANG_FORTRAN` | MILESTONE M4 | Fortran (free form): grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3941 | — |
| Language › F | Fortran (fixed form) | `IDM_LANG_FORTRAN_77` | MILESTONE M4 | Fortran (fixed form): grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3942 | — |
| Language › F | Freebasic | `IDM_LANG_FREEBASIC` | MILESTONE M4 | Freebasic: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3982 | — |
| Language › G | GDScript | `IDM_LANG_GDSCRIPT` | MILESTONE M4 | GDScript: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3999 | — |
| Language › G | Gui4Cli | `IDM_LANG_GUI4CLI` | MILESTONE M4 | Gui4Cli: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3968 | — |
| Language › H | Haskell | `IDM_LANG_HASKELL` | MILESTONE M4 | Haskell: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3961 | — |
| Language › H | Hollywood | `IDM_LANG_HOLLYWOOD` | MILESTONE M4 | Hollywood: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4000 | — |
| Language › H | HTML | `IDM_LANG_HTML` | MILESTONE M4 | HTML: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3918 | — |
| Language › I | INI file | `IDM_LANG_INI` | MILESTONE M4 | INI file: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3939 | — |
| Language › I | Inno Setup | `IDM_LANG_INNO` | MILESTONE M4 | Inno Setup: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3963 | — |
| Language › I | Intel HEX | `IDM_LANG_IHEX` | MILESTONE M4 | Intel HEX: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3975 | — |
| Language › J | Java | `IDM_LANG_JAVA` | MILESTONE M4 | Java: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3916 | — |
| Language › J | JSON5 | `IDM_LANG_JSON5` | MILESTONE M4 | JSON5: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3922 | — |
| Language › J | JSP | `IDM_LANG_JSP` | MILESTONE M4 | JSP: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3971 | — |
| Language | KIXtart | `IDM_LANG_KIX` | MILESTONE M4 | KIXtart: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3956 | — |
| Language › L | LaTeX | `IDM_LANG_LATEX` | MILESTONE M4 | LaTeX: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3987 | — |
| Language › L | LISP | `IDM_LANG_LISP` | MILESTONE M4 | LISP: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3947 | — |
| Language › L | Lua | `IDM_LANG_LUA` | MILESTONE M4 | Lua: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3926 | — |
| Language › M | Makefile | `IDM_LANG_MAKEFILE` | MILESTONE M4 | Makefile: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3938 | — |
| Language › M | Matlab | `IDM_LANG_MATLAB` | MILESTONE M4 | Matlab: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3960 | — |
| Language › M | Microsoft Transact-SQL | `IDM_LANG_MSSQL` | MILESTONE M4 | Microsoft Transact-SQL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3934 | — |
| Language › M | MMIXAL | `IDM_LANG_MMIXAL` | MILESTONE M4 | MMIXAL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3988 | — |
| Language › M | MS-DOS Style | `IDM_LANG_ASCII` | MILESTONE M4 | MS-DOS Style: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3935 | — |
| Language › N | Nim | `IDM_LANG_NIM` | MILESTONE M4 | Nim: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3989 | — |
| Language › N | Nncrontab | `IDM_LANG_NNCRONTAB` | MILESTONE M4 | Nncrontab: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3990 | — |
| Language › N | NSIS | `IDM_LANG_NSIS` | MILESTONE M4 | NSIS: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3945 | — |
| Language › O | Objective-C | `IDM_LANG_OBJC` | MILESTONE M4 | Objective-C: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3931 | — |
| Language › O | OScript | `IDM_LANG_OSCRIPT` | MILESTONE M4 | OScript: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3991 | — |
| Language › P | Pascal | `IDM_LANG_PASCAL` | MILESTONE M4 | Pascal: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3929 | — |
| Language › P | Perl | `IDM_LANG_PERL` | MILESTONE M4 | Perl: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3927 | — |
| Language › P | PHP | `IDM_LANG_PHP` | MILESTONE M4 | PHP: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3923 | — |
| Language › P | PostScript | `IDM_LANG_PS` | MILESTONE M4 | PostScript: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3952 | — |
| Language › P | PowerShell | `IDM_LANG_POWERSHELL` | MILESTONE M4 | PowerShell: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3969 | — |
| Language › P | Properties | `IDM_LANG_PROPS` | MILESTONE M4 | Properties: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3951 | — |
| Language › P | Purebasic | `IDM_LANG_PUREBASIC` | MILESTONE M4 | Purebasic: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3981 | — |
| Language › R | R | `IDM_LANG_R` | MILESTONE M4 | R: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3970 | — |
| Language › R | Raku | `IDM_LANG_RAKU` | MILESTONE M4 | Raku: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4002 | — |
| Language › R | REBOL | `IDM_LANG_REBOL` | MILESTONE M4 | REBOL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3992 | — |
| Language › R | Registry | `IDM_LANG_REGISTRY` | MILESTONE M4 | Registry: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3993 | — |
| Language › R | Resource file | `IDM_LANG_RC` | MILESTONE M4 | Resource file: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3937 | — |
| Language › R | Ruby | `IDM_LANG_RUBY` | MILESTONE M4 | Ruby: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3953 | — |
| Language › S | SAS | `IDM_LANG_SAS` | MILESTONE M4 | SAS: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4004 | — |
| Language › S | Scheme | `IDM_LANG_SCHEME` | MILESTONE M4 | Scheme: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3948 | — |
| Language › S | Smalltalk | `IDM_LANG_SMALLTALK` | MILESTONE M4 | Smalltalk: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3954 | — |
| Language › S | Spice | `IDM_LANG_SPICE` | MILESTONE M4 | Spice: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3995 | — |
| Language › S | SQL | `IDM_LANG_SQL` | MILESTONE M4 | SQL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3933 | — |
| Language › S | Structured Text | `IDM_LANG_STTXT` | MILESTONE M4 | Structured Text: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4007 | — |
| Language › S | Swift | `IDM_LANG_SWIFT` | MILESTONE M4 | Swift: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3977 | — |
| Language › S | S-Record | `IDM_LANG_SREC` | MILESTONE M4 | S-Record: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3974 | — |
| Language › T | TCL | `IDM_LANG_TCL` | MILESTONE M4 | TCL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3946 | — |
| Language › T | Tektronix extended HEX | `IDM_LANG_TEHEX` | MILESTONE M4 | Tektronix extended HEX: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3976 | — |
| Language › T | TeX | `IDM_LANG_TEX` | MILESTONE M4 | TeX: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3940 | — |
| Language › T | TOML | `IDM_LANG_TOML` | MILESTONE M4 | TOML: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:4003 | — |
| Language › T | txt2tags | `IDM_LANG_TXT2TAGS` | MILESTONE M4 | txt2tags: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3996 | — |
| Language › V | Visual Basic | `IDM_LANG_VB` | MILESTONE M4 | Visual Basic: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3932 | — |
| Language › V | Visual Prolog | `IDM_LANG_VISUALPROLOG` | MILESTONE M4 | Visual Prolog: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3997 | — |
| Language › V | VHDL | `IDM_LANG_VHDL` | MILESTONE M4 | VHDL: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3955 | — |
| Language › V | Verilog | `IDM_LANG_VERILOG` | MILESTONE M4 | Verilog: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3959 | — |
| Language | XML | `IDM_LANG_XML` | MILESTONE M4 | XML: grammar or lexer bridge + `langs.xml` entry | NppCommands.cpp:3919 | — |
| Language › User Defined Language | Define your language... | `IDM_LANG_USER_DLG` | MILESTONE M4 | UDL editor | NppCommands.cpp:1990 | — |
| Language › User Defined Language | Open User Defined Language folder... | `IDM_LANG_OPENUDLDIR` | MILESTONE M4 | `cx.reveal_path` on `userDefineLangs/` once the settings folder exists (M7) | NppCommands.cpp:4024 | — |
| Language | User-Defined | `IDM_LANG_USER` | MILESTONE M4 | the dynamic UDL language list | NppCommands.cpp:4008 | — |
| Settings | Style Configurator... | `IDM_LANGSTYLE_CONFIG_DLG` | MILESTONE M4 | Style Configurator (`stylers.xml`) | NppCommands.cpp:3898 | — |
| Settings › Import | Import style theme(s)... | `IDM_SETTING_IMPORTSTYLETHEMES` | MILESTONE M4 | theme import into `themes/` | NppCommands.cpp:3449 | — |
| Edit › Comment/Uncomment | Toggle Single Line Comment | `IDM_EDIT_BLOCK_COMMENT` | MILESTONE M4 | Moved from SMALL (C1b): doBlockComment (Notepad_plus.cpp:5529, ~300 lines) toggles each line with the language's `commentLine` from `langs.xml`, falling back to `commentStart`/`commentEnd`; Tessera reads no `langs.xml` before M4, and Zed's language comment prefixes differ | NppCommands.cpp:2201 | — |
| Edit › Comment/Uncomment | Block Comment | `IDM_EDIT_STREAM_COMMENT` | MILESTONE M4 | Moved from SMALL (C1b): doStreamComment (Notepad_plus.cpp:5836) wraps with `langs.xml`'s `commentStart`/`commentEnd` (M4) | NppCommands.cpp:2213 | — |
| Edit › Comment/Uncomment | Single Line Comment | `IDM_EDIT_BLOCK_COMMENT_SET` | MILESTONE M4 | Moved from SMALL (C1b): doBlockComment(cm_comment) prefixes every non-empty line, even one already commented, with `langs.xml`'s `commentLine` (M4) | NppCommands.cpp:2205 | — |
| Edit › Comment/Uncomment | Single Line Uncomment | `IDM_EDIT_BLOCK_UNCOMMENT` | MILESTONE M4 | Moved from SMALL (C1b): doBlockComment(cm_uncomment), or undoStreamComment when the language has no line comment; both read `langs.xml` comment symbols (M4) | NppCommands.cpp:2209 | — |
| Edit › Comment/Uncomment | Block Uncomment | `IDM_EDIT_STREAM_UNCOMMENT` | MILESTONE M4 | Moved from SMALL (C1b): undoStreamComment (Notepad_plus.cpp:9008) searches for `langs.xml`'s stream delimiters (M4) | NppCommands.cpp:2217 | — |
| File | Print... | `IDM_FILE_PRINT` | MILESTONE M5 | NSPrintOperation over the styled text (no dedicated milestone; M5 owns full coverage) | NppCommands.cpp:469 | — |
| File | Print Now | `IDM_FILE_PRINTNOW` | MILESTONE M5 | as Print, without the dialog | NppCommands.cpp:465 | — |
| Edit › Line Operations | Sort Lines In Locale Order Ascending | `IDM_EDIT_SORTLINES_LOCALE_ASCENDING` | MILESTONE M5 | macOS localized compare (`CFStringCompareWithOptionsAndLocale`) per windows-mapping.md (`SortLocale.cpp`) | NppCommands.cpp:1069 | — |
| Edit › Line Operations | Sort Lines In Locale Order Descending | `IDM_EDIT_SORTLINES_LOCALE_DESCENDING` | MILESTONE M5 | macOS localized compare, descending | NppCommands.cpp:1070 | — |
| Edit › Auto-Completion | Path Completion | `IDM_EDIT_AUTOCOMPLETE_PATH` | MILESTONE M5 | path completion provider (custom completion source) | NppCommands.cpp:3882 | — |
| Edit | Column Editor... | `IDM_EDIT_COLUMNMODE` | MILESTONE M5 | Column Editor dialog (insert text / number sequence) | NppCommands.cpp:1934 | — |
| View | Post-It | `IDM_VIEW_POSTIT` | MILESTONE M5 | hide menu-less chrome: tab bar, status bar, title; always on top | NppCommands.cpp:2484 | — Done in M5 with the menu bar and title bar kept (12-macos-integration.md) |
| View | Distraction Free Mode | `IDM_VIEW_DISTRACTIONFREE` | MILESTONE M5 | full screen + post-it chrome + centred text column (`workspace::ToggleCenteredLayout` covers only the last part) | NppCommands.cpp:2491 | — Done in M5: full screen, Post-It, pane zoom and centered layout (12-macos-integration.md) |
| View › Show Symbol | Show End of Line | `IDM_VIEW_EOL` | MILESTONE M5 | EOL glyphs need an editor element patch (vendored copy + portability-ledger row) | NppCommands.cpp:2587 | — |
| View › Show Symbol | Show Non-Printing Characters | `IDM_VIEW_NPC` | MILESTONE M5 | non-printing character glyphs; same element patch | NppCommands.cpp:2606 | — |
| View › Show Symbol | Show Control Characters & Unicode EOL | `IDM_VIEW_NPC_CCUNIEOL` | MILESTONE M5 | control chars and Unicode EOL glyphs; same element patch | NppCommands.cpp:2628 | — |
| View › Show Symbol | Show All Characters | `IDM_VIEW_ALL_CHARACTERS` | MILESTONE M5 | space/tab + EOL + NPC together; depends on the EOL patch | NppCommands.cpp:2666 | — |
| View › Show Symbol | Show Wrap Symbol | `IDM_VIEW_WRAP_SYMBOL` | MILESTONE M5 | wrap indicator glyph; same element patch | NppCommands.cpp:2747 | — |
| View › Tab | Apply Color 1 | `IDM_VIEW_TAB_COLOUR_1` | MILESTONE M5 | tab colour 1: Zed's tab has no colour hook (element patch or custom tab content) | NppCommands.cpp:1308 | — |
| View › Tab | Apply Color 2 | `IDM_VIEW_TAB_COLOUR_2` | MILESTONE M5 | tab colour 2: Zed's tab has no colour hook (element patch or custom tab content) | NppCommands.cpp:1309 | — |
| View › Tab | Apply Color 3 | `IDM_VIEW_TAB_COLOUR_3` | MILESTONE M5 | tab colour 3: Zed's tab has no colour hook (element patch or custom tab content) | NppCommands.cpp:1310 | — |
| View › Tab | Apply Color 4 | `IDM_VIEW_TAB_COLOUR_4` | MILESTONE M5 | tab colour 4: Zed's tab has no colour hook (element patch or custom tab content) | NppCommands.cpp:1311 | — |
| View › Tab | Apply Color 5 | `IDM_VIEW_TAB_COLOUR_5` | MILESTONE M5 | tab colour 5: Zed's tab has no colour hook (element patch or custom tab content) | NppCommands.cpp:1312 | — |
| View › Tab | Remove Color | `IDM_VIEW_TAB_COLOUR_NONE` | MILESTONE M5 | remove tab colour; same hook | NppCommands.cpp:1307 | — |
| View | Text Direction RTL | `IDM_EDIT_RTL` | MILESTONE M5 | record reason: GPUI text layout has no RTL paragraph direction | NppCommands.cpp:4091 | — |
| View | Text Direction LTR | `IDM_EDIT_LTR` | MILESTONE M5 | record reason with RTL | NppCommands.cpp:4092 | — |
| Settings | Shortcut Mapper... | `IDM_SETTING_SHORTCUT_MAPPER` | MILESTONE M5 | Shortcut Mapper (`shortcuts.xml`) | NppCommands.cpp:3498 | — |
| Tools › MD5 | Generate... | `IDM_TOOL_MD5_GENERATE` | MILESTONE M5 | MD5 dialog (hashing tools) | NppCommands.cpp:3580 | — |
| Tools › MD5 | Generate from files... | `IDM_TOOL_MD5_GENERATEFROMFILE` | MILESTONE M5 | MD5 of chosen files | NppCommands.cpp:3589 | — |
| Tools › MD5 | Generate from selection into clipboard | `IDM_TOOL_MD5_GENERATEINTOCLIPBOARD` | MILESTONE M5 | MD5 of each selected line to clipboard | NppCommands.cpp:3598 | — |
| Tools › SHA-1 | Generate... | `IDM_TOOL_SHA1_GENERATE` | MILESTONE M5 | SHA-1 dialog (hashing tools) | NppCommands.cpp:3623 | — |
| Tools › SHA-1 | Generate from files... | `IDM_TOOL_SHA1_GENERATEFROMFILE` | MILESTONE M5 | SHA-1 of chosen files | NppCommands.cpp:3632 | — |
| Tools › SHA-1 | Generate from selection into clipboard | `IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD` | MILESTONE M5 | SHA-1 of each selected line to clipboard | NppCommands.cpp:3677 | — |
| Tools › SHA-256 | Generate... | `IDM_TOOL_SHA256_GENERATE` | MILESTONE M5 | SHA-256 dialog (hashing tools) | NppCommands.cpp:3641 | — |
| Tools › SHA-256 | Generate from files... | `IDM_TOOL_SHA256_GENERATEFROMFILE` | MILESTONE M5 | SHA-256 of chosen files | NppCommands.cpp:3650 | — |
| Tools › SHA-256 | Generate from selection into clipboard | `IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD` | MILESTONE M5 | SHA-256 of each selected line to clipboard | NppCommands.cpp:3678 | — |
| Tools › SHA-512 | Generate... | `IDM_TOOL_SHA512_GENERATE` | MILESTONE M5 | SHA-512 dialog (hashing tools) | NppCommands.cpp:3659 | — |
| Tools › SHA-512 | Generate from files... | `IDM_TOOL_SHA512_GENERATEFROMFILE` | MILESTONE M5 | SHA-512 of chosen files | NppCommands.cpp:3668 | — |
| Tools › SHA-512 | Generate from selection into clipboard | `IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD` | MILESTONE M5 | SHA-512 of each selected line to clipboard | NppCommands.cpp:3679 | — |
| Macro | Start Recording | `IDM_MACRO_STARTRECORDINGMACRO` | MILESTONE M5 | macro recorder | NppCommands.cpp:1444 | — |
| Macro | Stop Recording | `IDM_MACRO_STOPRECORDINGMACRO` | MILESTONE M5 | macro recorder | NppCommands.cpp:1445 | — |
| Macro | Playback | `IDM_MACRO_PLAYBACKRECORDEDMACRO` | MILESTONE M5 | macro replay | NppCommands.cpp:1476 | — |
| Macro | Save Current Recorded Macro... | `IDM_MACRO_SAVECURRENTMACRO` | MILESTONE M5 | macro to `shortcuts.xml` | NppCommands.cpp:1500 | — |
| Macro | Run a Macro Multiple Times... | `IDM_MACRO_RUNMULTIMACRODLG` | MILESTONE M5 | run macro N times dialog | NppCommands.cpp:1483 | — |
| Run | Run... | `IDM_EXECUTE` | MILESTONE M5 | Run dialog (`/bin/zsh -c`, variables per windows-mapping.md) | NppCommands.cpp:2948 | — |
| Run | Validate shortcuts.xml | `IDM_EXECUTE_VALIDATE_SHORTCUTSXML` | MILESTONE M5 | HMAC validate flow with the Keychain key | NppCommands.cpp:2958 | — |
| Edit | Begin/End Select | `IDM_EDIT_BEGINENDSELECT` | MILESTONE M5 | Moved from SMALL (C1b): while started Notepad++ checks the item and disables its column-mode sibling (NppCommands.cpp:929); `menus.rs` builds every item unchecked and enabled, so the menu state needs menus.rs work | NppCommands.cpp:925 | — |
| Edit | Begin/End Select in Column Mode | `IDM_EDIT_BEGINENDSELECT_COLUMNMODE` | MILESTONE M5 | Moved from SMALL (C1b): as Begin/End Select, plus a rectangular selection (SC_SEL_RECTANGLE) Zed's editor has no mode for | NppCommands.cpp:926 | — |
| Edit | Column Mode... | `IDM_EDIT_COLUMNMODETIP` | MILESTONE M5 | Moved from SMALL (C1b): its text teaches Alt-drag, Alt+Shift+arrows and Begin/End Select in Column Mode; Tessera's equivalents come with M5's key bindings and Begin/End Select | NppCommands.cpp:1917 | — |
| File › Open Containing Folder | Folder as Workspace | `IDM_FILE_CONTAININGFOLDERASWORKSPACE` | MILESTONE M6 | Folder as Workspace panel rooted at the file's folder | NppCommands.cpp:273 | — |
| File | Open Folder as Workspace... | `IDM_FILE_OPENFOLDERASWORKSPACE` | MILESTONE M6 | Folder as Workspace panel | NppCommands.cpp:325 | — |
| Edit | Character Panel | `IDM_EDIT_CHAR_PANEL` | MILESTONE M6 | Character Panel | NppCommands.cpp:1096 | — |
| Edit | Clipboard History | `IDM_EDIT_CLIPBOARDHISTORY_PANEL` | MILESTONE M6 | Clipboard History panel | NppCommands.cpp:1113 | — |
| View › Project Panels | Project Panel 1 | `IDM_VIEW_PROJECT_PANEL_1` | MILESTONE M6 | Project panel 1 | NppCommands.cpp:1168 | — |
| View › Project Panels | Project Panel 2 | `IDM_VIEW_PROJECT_PANEL_2` | MILESTONE M6 | Project panel 2 | NppCommands.cpp:1169 | — |
| View › Project Panels | Project Panel 3 | `IDM_VIEW_PROJECT_PANEL_3` | MILESTONE M6 | Project panel 3 | NppCommands.cpp:1170 | — |
| View | Folder as Workspace | `IDM_VIEW_FILEBROWSER` | MILESTONE M6 | Folder as Workspace panel | NppCommands.cpp:1211 | — |
| View | Document Map | `IDM_VIEW_DOC_MAP` | MILESTONE M6 | Document Map (`editor::ToggleMinimap` is a candidate base) | NppCommands.cpp:1249 | — |
| View | Document List | `IDM_VIEW_DOCLIST` | MILESTONE M6 | Document List | NppCommands.cpp:1146 | — |
| View | Function List | `IDM_VIEW_FUNC_LIST` | MILESTONE M6 | Function List | NppCommands.cpp:1288 | — |
| Window | Windows... | `IDM_WINDOW_WINDOWS` | MILESTONE M6 | Windows dialog (document list with sort/close/activate) | NppCommands.cpp:4120 | — |
| Edit › Insert | Date Time (customized) | `IDM_EDIT_INSERT_DATETIME_CUSTOMIZED` | MILESTONE M7 | format string comes from `config.xml` `dateTimeFormat` | NppCommands.cpp:205 | — |
| Edit › On Selection | Change Search Engine... | `IDM_EDIT_CHANGESEARCHENGINE` | MILESTONE M7 | Preferences > Search Engine | NppCommands.cpp:888 | — |
| Settings | Preferences... | `IDM_SETTING_PREFERENCE` | MILESTONE M7 | Preferences dialog | NppCommands.cpp:3509 | — |
| Settings | Edit Popup ContextMenu | `IDM_SETTING_EDITCONTEXTMENU` | MILESTONE M7 | open `contextMenu.xml` from the settings folder | NppCommands.cpp:3521 | — |
| Settings › Import | Import plugin(s)... | `IDM_SETTING_IMPORTPLUGIN` | MILESTONE M8 | plugin import | NppCommands.cpp:3429 | — |
| Plugins | Open Plugins Folder... | `IDM_SETTING_OPENPLUGINSDIR` | MILESTONE M8 | plugins folder | NppCommands.cpp:3488 | — |

## WINDOWS

| Menu | Command | IDM | Class | Zed action or how | Notepad++ source (NppCommands.cpp:line) | Difference |
|---|---|---|---|---|---|---|
| File › Open Containing Folder | cmd | `IDM_FILE_OPEN_CMD` | WINDOWS | macOS equivalent: Terminal.app at the file's folder (`open -a Terminal <dir>`); `editor::OpenInTerminal` needs terminal_view, which is not linked | NppCommands.cpp:241 | Terminal, not cmd |
| File › Open Containing Folder | PowerShell | `IDM_FILE_OPEN_POWERSHELL` | WINDOWS | macOS equivalent per windows-mapping.md: the user's login shell (`$SHELL`) in Terminal.app at the file's folder | NppCommands.cpp:248 | no PowerShell; the login shell instead |
| Edit | Read-Only Attribute in Windows | `IDM_EDIT_TOGGLESYSTEMREADONLY` | WINDOWS | macOS equivalent: toggle the owner write bit (`chmod u±w`) and refresh the buffer capability | NppCommands.cpp:2301 | POSIX permission, not the Windows attribute |
| View › View Current File in | IE | `IDM_VIEW_IN_IE` | WINDOWS | disable with reason: Internet Explorer does not exist on macOS | NppCommands.cpp:2502 | — |
| ? | Update Tessera | `IDM_UPDATE_NPP` | WINDOWS | disable with reason: Notepad++'s updater is WinGUp (Windows); Tessera ships no updater and makes no unrequested network calls | NppCommands.cpp:3816 | — |
| ? | Set Updater Proxy... | `IDM_CONFUPDATERPROXY` | WINDOWS | disable with reason: WinGUp proxy setting; no updater on macOS | NppCommands.cpp:3817 | — |
