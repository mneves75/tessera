# 04 — Search and replace (M3)

Sources at tag `v8.9.9` (paths under `PowerEditor/src/` unless they start with `boostregex/`, `lexilla/` or
`scintilla/`): `ScintillaComponent/FindReplaceDlg.cpp/.h`, `ScintillaComponent/ScintillaEditView.cpp`,
`NppCommands.cpp`, `Parameters.cpp/.h`, `boostregex/BoostRegExSearch.cxx`,
`boostregex/UTF8DocumentIterator.cxx`, `scintilla/include/BoostRegexSearch.h`. Unless this chapter
names another file, a bare `:<line>` means `FindReplaceDlg.cpp`. Every rule stays unverified until
its fixture exists ([14-conformance.md](14-conformance.md)).

M3 ships in three rounds, each usable end to end:

| Round | Scope | Requirement blocks |
|---|---|---|
| M3a | Find, Replace and Mark tabs on the current document: Find Next/Previous, Replace, Replace All, Count, Mark All, Clear all marks, Copy Marked Text, status line, history in memory | this chapter, below |
| M3b | Search results panel (`Finder`, `LexSearchResult`), Find All in current / all open documents, Replace All in all open documents, Find in Files, Replace in Files | written before M3b: `Finder` (`:567–903`, `:5735–6240`), `Notepad_plus::replaceInOpenedFiles` (`Notepad_plus.cpp:1321`), `replaceInFiles`, `findInFiles`, `findInOpenedFiles`, `findInCurrentFile` (`Notepad_plus.cpp:2049–2600`) |
| M3c | Incremental search bar, Find (Volatile) Next/Previous, Select and Find Next/Previous, Mark All with styles 1–5, smart highlighting | written before M3c: `FindIncrementDlg` (`:6412–6800`), `NppCommands.cpp:1636–1700`, `SmartHighlighter.cpp` |

## Architecture (ADR 0008)

The search functions themselves are an extract of `FindReplaceDlg.cpp` in
`archive/swift/Sources/NppCore/search/` (removed in 0.6.0; see tag `v0.5.0`), driving the editor view through an Objective-C messaging protocol
([ADR 0008](../adr/0008-search-extract.md)). Swift owns the dialog and the steps of each command
handler that this chapter lists. The extract owns everything from `processFindNext`,
`processReplace`, `processAll` and `processRange` downward. A rule cited to a line inside those
functions comes with the extract, and the fixture proves it. A rule cited to a handler is Swift's
to implement as written here.

## Search modes

| Mode | Query handling | Scintilla flags |
|---|---|---|
| Normal | literal | `SCFIND_MATCHCASE?`, `SCFIND_WHOLEWORD?` |
| Extended | escapes converted first (SRCH-EXT-1), then literal | same as Normal |
| Regular expression | Boost.Regex through `SCI_OWNREGEX` | `SCFIND_REGEXP | SCFIND_POSIX`, plus `SCFIND_REGEXP_DOTMATCHESNL` when ". matches newline" is on |

`Searching::buildSearchFlags` (`FindReplaceDlg.h:124–129`) composes these flags. Each operation then
adds Notepad++'s own flags (`scintilla/include/BoostRegexSearch.h:4–10`):

| Operation | Added flags | Source |
|---|---|---|
| Find Next / Previous | `EMPTYMATCH_ALL | SKIPCRLFASONE` | `:3066–3067` |
| Replace's search for the next match | `EMPTYMATCH_NOTAFTERMATCH | SKIPCRLFASONE` | `:3070–3071` |
| Replace's check of the current match | `EMPTYMATCH_ALL | EMPTYMATCH_ALLOWATSTART | SKIPCRLFASONE` | `:3074–3075` |
| Replace All, Count, Mark All (and Find All in M3b) | `SKIPCRLFASONE | EMPTYMATCH_NOTAFTERMATCH` | `:3540–3545` |

SRCH-CRLF-1: when the start position sits between a CR and an LF, empty matches are off for that
search (`EMPTYMATCH_NONE`, `:3083–3087`), so a zero-length match never lands inside a line break.

## Regex semantics

- Engine: Notepad++'s `boostregex/BoostRegExSearch.cxx`, compiled unmodified (M0). Replacement
  uses Boost `format_all` (`$1`, `\1`, `$&`, `(?1yes:no)`, `\U…\E`, `\L…\E`).
- Every document is UTF-8 (ADR 0006), so the regex always walks `UTF8DocumentIterator`.
  `AnsiDocumentIterator` is compiled but never selected. The iterator yields UTF-16 code units
  (`UTF8DocumentIterator.cxx:155–165`): a character above U+FFFF counts as two units for `.`,
  `{n}` and lookbehind lengths. Fixtures SRCH-SMP-*.
- An invalid pattern makes the search return −2 (`FIND_INVALID_REGULAR_EXPRESSION`,
  `FindReplaceDlg.h:48`). The status line then shows "Find: Invalid Regular Expression", with
  Boost's message as its tooltip (`setStatusbarMessageWithRegExprErr`, `:4486–4499`, through
  `SCI_GETBOOSTREGEXERRMSG`, which `NPEEditorView` answers).
- Backward regex search is blocked unless `regexBackward4PowerUser` is on (SRCH-OPT-1, SRCH-FIND-1).

## SRCH-EXT-1 — Extended mode

`Searching::convertExtendedToString` (`:132–223`) and `readBase` (`:225–255`) work on the query as
UTF-16 units, in place, and come with the extract:

| Escape | Result |
|---|---|
| `\r` `\n` `\t` `\0` `\\` | CR, LF, TAB, NUL, backslash |
| `\b` + 8 binary digits, `\o` + 3 octal, `\d` + 3 decimal, `\x` + 2 hex, `\u` + 4 hex | that value as one UTF-16 unit, not range-checked: `\d999` is U+03E7, `\o777` is U+01FF |
| anything else, too few characters left, or a non-digit among the digits | kept literally: backslash + character |

Edge cases the fixtures pin down:

- Hex digits are case-insensitive. `readBase` stops at the first non-digit, so a short tail such
  as `\x4` stays literal.
- After a numeric escape the remaining-character count is not reduced by the digits
  (`:191–197`). The effect: a lone trailing backslash after a numeric escape turns into backslash
  plus NUL (`\x41\` becomes `A`, `\`, NUL), while `ab\` stays `ab\`.
- `😀` gives two units that the UTF-8 conversion joins into U+1F600.

SRCH-EXT-NUL: the extract's `searchInTarget` (`ScintillaEditView.cpp:2901–2909`) sends Scintilla
`max(n, s)` bytes, where `n` is the query's UTF-16 length and `s` is the UTF-8 length up to its
first NUL. So `\0` finds a NUL byte, `a\0` finds `a` + NUL, and `é\0` finds `é` alone. Notepad++
reads bytes left in its conversion buffer when the NUL is not the last unit (`a\0b`). Tessera's
compat `wchar2char` writes the whole conversion instead, so those bytes are the query's own. That
is a recorded exception. A replacement is cut at its first NUL in both Extended and Regex mode
(`replaceTarget` and `replaceTargetRegExMode` pass length −1, `ScintillaEditView.cpp:2947–2969`).

## SRCH-OPT-1 — Options and their state

`FindOption` (`FindReplaceDlg.h:85–111`) carries the options into the extract. The dialog holds
two copies of each option, and they can disagree; persistence (M7) writes the `FindHistory` copy:

- When the dialog is created, its controls are filled from `FindHistory` (`fillFindHistory`,
  `:402–488`), and then the options are read back from the controls (`initOptionsFromDlg`,
  `:4962–4981`).
- If the history's mode is Regex, the dialog clears and disables Match whole word, clears
  Backward, enables Backward and Find Previous only with `regexBackward4PowerUser`, and enables
  ". matches newline" (`:438–450`).
- Toggling a checkbox writes both copies (`:2730–2817`). Mark line and Purge write only on the Mark
  tab.
- Picking a mode (`:2742–2792`) sets `_searchType` and the history's `searchMode`, and enables
  ". matches newline" only for Regex. Picking Regex sets the option's whole word to false and
  unchecks it, but leaves the history's `matchWord` as it was. Without `regexBackward4PowerUser`
  it also unchecks Backward and sets the direction to down. Match whole word is disabled exactly
  while Regex is on. Backward and Find Previous are disabled while Regex is on, unless
  `regexBackward4PowerUser` is set.
- In selection (SRCH-INSEL-1) is never persisted.
- ". matches newline" is enabled only for Regex, set again on every activation (`:1897-1905`). A
  disabled box takes no click. Model: `npp_core::search::dialog` (`Dialog`, `History`), tests in
  that file.

SRCH-INSEL-1 (`:1830–1880`): each time the dialog becomes active, In selection is enabled only if
the selection holds at least one character (`SCI_COUNTCHARACTERS`) and is neither rectangular nor
multiple. When `inSelectionAutocheckThreshold` is not 0, the checkbox is set to
`enabled && characters >= threshold`. The option is `enabled && checked`. Notepad++ drops a
queued Count, Find All, Replace All, Mark All or Clear All click when that activation changed the
checkbox, and warns. Tessera recomputes on panel activation before any button can act, so that
case cannot occur: an exception, recorded. App test:
`find_window::tests::in_selection_follows_activation_and_scopes_count`.

## SRCH-FILL-1 — Opening the dialog

Find, Replace and Mark (`NppCommands.cpp:1556–1572`) open the dialog on that tab. Then, when
`fillFindFieldWithSelected` is on, they fill Find what (`setSearchTextWithSettings`, `:5718–5733`):

- The text is the selection. With an empty selection and `fillFindFieldSelectCaret` on, the word at
  the caret is selected first (`getSelectedTextToWChar`, `ScintillaEditView.cpp`; word range from
  `SCI_WORDSTARTPOSITION`/`SCI_WORDENDPOSITION` with `onlyWordCharacters`).
- The field is filled only if the text is non-empty and at most `fillFindWhatThreshold` characters
  long. The text is inserted as it is, line breaks included, and is then fully selected
  (`setSearchText`, `:4174–4188`).

Find Next and Find Previous do nothing until the dialog has been opened once this session
(`NppCommands.cpp:1604`). Test: `find_window::tests::find_next_waits_for_the_dialog_and_outlives_its_window`.

Select and Find Next and Previous (`NppCommands.cpp:1636-1670`) create the dialog without showing
it, put the selected text (`setSearchText()`, `:5701-5713`: the word at a caret, at most
`fillFindWhatThreshold` characters) in Find what and search for it as Normal text with the
dialog's other options, in the command's direction; nothing happens without such text. Test:
`set_and_find_takes_the_selection`.

On macOS, Use Selection for Find (⌘E) follows MAC-FIND-1. It seeds the hidden dialog and the
Find pasteboard from the selection while leaving the search mode and direction in place.

## SRCH-FIND-1 — Find Next / Find Previous

The dialog's Find Next button (default button), the ▲/▼ buttons of 2-button mode, and the menu
commands all run this (`:2107–2175`; menu `NppCommands.cpp:1601–1634`):

1. Clear the status line. Read Find what (at most 16,383 UTF-16 units, `FINDREPLACE_MAXLENGTH`,
   `NppConstants.h:295`) and add it to the Find history (SRCH-HIST-1). The menu commands do neither:
   they search for the current field text with the dialog's options.
2. Direction: ▲ or Find Previous means up, ▼ or Find Next means down. The default button uses the
   dialog's direction, reversed while Shift is held. This override applies to this search only.
3. Up + Regex without `regexBackward4PowerUser` shows the message box below and does not search.
4. Otherwise run `processFindNext` (`:2972–3179`). The extract owns: an empty query returns false;
   Extended conversion; start = selection end (down), or selection end − 1 (up, so −1 at position 0,
   `:3029–3033`); search to the document end (down) or to 0 (up); SRCH-CRLF-1; on no match with Wrap
   around, one more search over the whole document, reporting `FSEndReached` (down) or
   `FSTopReached` (up). A match is shown by `displaySectionCentered` (`:257–296`): lines unfolded,
   the match centered when off screen, the anchor at its start and the caret at its end, whatever
   the direction. A zero-length match shows the calltip `^ zero length match` at it
   (`:3161-3166`); each search cancels the last one first (`:3009`), and Close does (`:2088`).
   Macro recording is paused around the selection change. App test:
   `find_window::tests::zero_length_match_shows_the_calltip`.
5. Status line: `FSEndReached` → "Find: Reached document end, first occurrence from the top found."
   `FSTopReached` → "Find:  Reached document beginning, first occurrence from the bottom found." (two
   spaces, `FindReplaceDlg.h:59–60`). Not found and invalid regex come from the extract (SRCH-STAT-1).

Message box for step 3 (`regexBackwardMsgBox`, `:4142–4170`), title "Regex backward search
disabled", OK and Cancel, information icon:

> By default, backward regex searching is disabled due to potentially unexpected results. To perform
> a backward search, open the Find dialog and select either normal or extended search mode instead of
> regular expression.
> Press the OK button to open the Find dialog or set focus on it.
>
> If you require the backward regex searching feature, consult the user manual for instructions on
> enabling it.

OK opens the Find tab and focuses the Regular expression radio button (SRCH-MAC-1 exception).
Test: `find_window::tests::regex_backward_refused`.

Find (Volatile) Next and Previous (`NppCommands.cpp:1691-1712`) search for the selected text
(`getSelectedTextToWChar` with its default `expand = true`, `ScintillaEditView.h:306`,
`.cpp:2862-2872`):

- With an empty main selection, the word at its caret becomes the main selection
  (`getWordRange`, `:3891-3897`, ported as `npp_core::search::word_at`; `SCI_SETSELECTIONSTART`
  sets the main range only, `Editor.cxx:6900-6909`). With no word beside the caret nothing happens.
- Several selections give their texts joined in the order they were made, each followed by the
  document's EOL (`SCI_GETSELTEXT`, `Editor.cxx:4493-4514`); the search starts from the main one.
  Test: `find::tests::volatile_joins_every_selection`. When that text is not found, every range
  stays selected, the expanded word as the main one (a failed search returns before selecting,
  `:3141-3142`). Test: `find::tests::volatile_not_found_keeps_every_selection`.
- The search is Normal, ignoring case and whole word, with wrap around, in the command's
  direction; its status goes to the dialog's status line, a not-found one with the dialog's
  scope. Tests: `find_window::tests::volatile_reports_to_the_dialog` (wrapped) and, for the
  not-found and invalid-regex lines, `not_found_and_invalid_regex_status`.

Tessera runs every search on the document's view (M3 plan, "Coordinates") in `find.rs`. Each
buffer keeps one search document while its text and format are unchanged, because the regex
wrapper is stateful (`BoostRegExSearch.cxx:296-330`); an edit or a format change rebuilds it.
A buffer that is not one document, an undecodable one, or one whose text has no view is not
searched. Test: `find::tests::find_next_selects_in_crlf_document`. A match inside a fold is
unfolded before it is selected, as step 4's `displaySectionCentered` does (`SCI_ENSUREVISIBLE` on
both ends' lines, `:259-261`); Zed would otherwise move the selection to the fold's start. Test:
`find::tests::find_next_unfolds_the_match`.

## SRCH-REPL-1 — Replace

The handler (`:2326–2345`) runs on the Replace tab only. It reads Find what and Replace with, adds
Replace with and then Find what to their histories, and calls `processReplace` (`:3185–3317`). The
extract owns the rest:

- An empty query does nothing.
- A read-only document → "Replace: Cannot replace text. The current document is read only."
- The function first searches from the selection start with the "current match" flags. Only if that
  match is exactly the current selection is it replaced: Regex through `SCI_REPLACETARGETRE`,
  Extended after converting the replacement, Normal literally. The caret then goes to the end of
  the replacement.
- With `replaceStopsWithoutFindingNext` on → "Replace: 1 occurrence was replaced." Otherwise it
  searches for the next match with the "next" flags. A wrap reports "Replace: Reached document end,
  started from top." or "Replace: Reached document beginning, started from bottom."
  (`FindReplaceDlg.h:61–62`). Otherwise the status is "Replace: 1 occurrence was replaced. The next
  occurrence found." or "… No more occurrences were found."
- When the selection was not a match, nothing is replaced and the first match is selected. So when
  the selection is not a match, the first click only selects the next match.
- No match at all → "Replace: no occurrence was found " + scope (SRCH-STAT-1), with the
  not-found reason. Both apply only if no earlier message left a tooltip (`:3297–3313`).
- Both searches run with `_incrementalType = FirstIncremental` (`:3202`), so `processFindNext`
  shows no not-found message of its own and starts each from the selection start (up: its end,
  `:3036–3061`). The first uses `EMPTYMATCH_ALL | ALLOWATSTART`, the second
  `EMPTYMATCH_NOTAFTERMATCH` (`:3063–3077`). The second starts at the caret after the
  replacement, so going up it can find the replacement itself. Replacing the last match keeps
  the regex wrapper's continuation (`BoostRegExSearch.cxx:144–163`): `x*` replaced at 0 next
  finds the empty match after the following character, not at the caret.
- A regex error in the second search sets its message, but `processFindNext` leaves `FSFound`
  (`:2975`, `:3142–3147`), so the line ends "… No more occurrences were found."
- `replaceStopsWithoutFindingNext` is read from config.xml in M7; until then it is off (its
  default) and the Replace tab has no checkbox for it.
- Model: `Searcher::replace` (with `Replace` and `Next`) and `status::replace`; fixtures
  SRCH-REPL-01…05 and the `replace` check of SRCH-REPL-06, test `replace_names_what_happened`.
- In the app (`find::replace`, the Replace tab's Replace button): the replacement reaches the
  buffer as one undoable edit through `Documents::apply_view_edits`, and the search document is
  then rebased on the edited buffer rather than rebuilt, so a Find Next continues the second
  search as Notepad++'s does. A zero-length next match shows the calltip; Replace's own edit,
  which reaches the editor after it, does not cancel it (the cancel compares buffer versions).
  Tests: `find_window::tests::replace_selects_then_replaces`, `replace_keeps_the_search_state`,
  `replace_refuses_read_only`.

## SRCH-ALL-1 — Replace All, Count, Mark All

The handlers: Replace All `:2542–2604` (Replace tab), Count `:2605–2658` (Find tab), Mark All
`:2659–2712` (Mark tab). Each one clears the status line, reads its fields, and updates history.
Replace All updates Replace with and then Find what; Count and Mark update Find what. Then it
calls `processAll`:

- Replace All checks read-only first ("Replace: Cannot replace text. The current document is read
  only.", `:2549-2554`) and wraps `processAll` in `SCI_BEGINUNDOACTION`/`SCI_ENDUNDOACTION`, so one Undo
  reverts it.
  In the app, the edits of the view go to the buffer as one `Buffer::edit` batch through
  `Documents::apply_view_edits`; the search document is dropped after each Replace All. App tests:
  `find_window::tests::replace_all_is_one_undo`, `replace_cr_saves_lone_lf_byte_exact`,
  `read_only_refused`.
- `processAll` (`:3341–3462`) picks the range: from the selection start to the end (down), or from
  0 to the selection end (up). Wrap around or a whole-document request (`isEntire`) widens it to
  the whole document. In selection narrows Count, Mark All and Replace All to the selection.
- Modification events are off during the loop (`SCI_SETMODEVENTMASK 0`). After a Replace All that
  replaced something, the buffer is marked modified and the host is told
  (`NPPM_INTERNAL_DOCMODIFIEDBYREPLACEALL`). Swift then refreshes everything that watches the
  document: tab dirty state, the other view of a clone, the status bar.
- After a Replace All in selection that replaced something, the selection becomes the replaced
  range. If that range is empty, In selection is unchecked (when the threshold is not 0) and
  disabled (`:3445–3460`). The option itself (`_options._isInSelection`) keeps its value until
  the next activation reads the box (`:1881`), so a second Replace All before then still works on
  the empty range, as in Notepad++. Model: `dialog::Dialog::selection_emptied`; tests
  `replace_all_emptying_the_selection_unchecks_in_selection` (npp_core and tessera).
- `processRange` (`:3464–3846`) loops from the range start. Each match is processed. The next
  search starts at match end + replace delta and the range end moves by the delta. A match that ends
  past the range end is not processed and ends the loop; the loop also ends after a match that ends
  exactly at the range end.
  - Replace All: Regex replaces through `SCI_REPLACETARGETRE`, the other modes literally, with the
    Extended replacement converted beforehand.
  - Mark All: fills indicator 31 (`SCE_UNIVERSAL_FOUND_STYLE`) over each non-empty match; a
    zero-length Regex match sets the "matches empty strings" flag. With Bookmark line on, every
    line from the match start to its end gets marker 20 (`MARK_BOOKMARK`).
  - Count: counts. A zero-length Regex match sets the flag.
  - Before Mark All, Purge for each search clears earlier marks (`clearMarks`).
- Status: "Replace All: 1 occurrence was replaced" / "Replace All: N occurrences were replaced",
  "Count: 1 match" / "Count: N matches", "Mark: 1 match" / "Mark: N matches", each followed by a
  space and the scope. Count formats N with the user's digit grouping (`commafyInt`,
  `Common.cpp`); Replace All and Mark use plain digits. Zero results outside the most lax mode
  add the not-found reason. Otherwise, for Count and Mark, a set "matches empty strings" flag adds
  "The given regular expression matches empty strings." The flag is never cleared during the
  session (`:3730`, `:3788`), and Tessera keeps that.
  Model: `marks::mark_status` and `marks::scope`; the flag is `dialog::Dialog::regex_empty_found`.
  Replace All's line (`:2575-2597`) and the read-only one: `status::replace_all` and
  `status::replace_read_only`, test `replace_all_names_count_and_scope`.

SRCH-MARK-2:

- Clear all marks (`:2713–2722`, `clearMarks` `:4843–4879`) clears indicator 31 in the selection
  (In selection) or the whole document. With Bookmark line on, it also deletes marker 20 from those
  lines: one bookmark from each line of the selection (`SCI_MARKERDELETE`, `:4845-4866`), so of
  two a join left on one line one stays (`marks::tests::scoped_clear_removes_one_bookmark_of_a_joined_line`),
  and every bookmark when not In selection (`SCI_MARKERDELETEALL`). Then it clears the status line.
- Copy Marked Text (`NppCommands.cpp:1893–1897`, `markedTextToClipboard`,
  `ScintillaEditView.cpp:4739–4821`, part of the extract) copies each run of indicator 31, in document order. The
  separator is `\r\n----\r\n` when any run contains a CR or LF and there is more than one run,
  otherwise `\r\n`. With more than one run, a trailing `\r\n` is added. The text goes to the
  pasteboard as plain text. It does nothing when nothing is marked.
- Each mark layer is a Scintilla indicator: filled runs kept merged, so touching matches make one
  run (`RunStyles.cxx:130-196`). A fill or clear that is empty or ends past the text changes
  nothing. A query before the text reads the first run and one past it the last
  (`Partitioning.h:177-196`). An indicator with nothing filled is deleted, and its start and end
  read 0 (`Decoration.cxx:196-306`). Model: `npp_core::search::marks`, fixtures SRCH-MARK-01…05.
- The Mark tab (Search > Mark..., `IDM_SEARCH_MARK`, `NppCommands.cpp:1558-1567`) shows Bookmark
  line and Purge for each search (`enableMarkAllControls`, `FindReplaceDlg.cpp:4286-4296`), and
  Mark All, Clear all marks and Copy Marked Text in place of Find Next, Find Previous and Count
  (`enableMarkFunc`, `:5496-5530`). Its default button, Return, is Mark All
  (`setDefaultButton(IDCMARKALL)`, `:5527`). Jump Down and Jump Up > Find Mark Style
  (`IDM_SEARCH_GONEXTMARKER_DEF`, `GOPREVMARKER_DEF`) and Copy Styled Text > Find Mark Style
  (`IDM_SEARCH_MARKEDTOCLIP`) act on indicator 31 (SRCH-STYLE-1).
- In the app (`crates/tessera/src/marks.rs`) each document keeps its six layers as anchor ranges,
  so edits move them; each command rebuilds the model over the view and stores its runs back.
  Every full editor of the document paints them, one opened later too, in `stylers.model.xml`'s
  colours (`:2003-2011`) at alpha 100 (`ScintillaEditView.cpp:454-463`) until M4. A run end
  between the CR and the LF of a CR LF is kept as that break plus a flag, so a mark over the CR
  alone or the LF alone copies exactly that byte (`ScintillaEditView.cpp:4765-4787`). After an
  edit that deletes text, two runs it brings together become one, as `RunStyles::DeleteRange`
  merges them (`RunStyles.cxx:235-253`), so text typed at the join, or replacing the text
  between in one edit, is marked (`InsertSpace`, `:199-224`). Text typed just before a run that
  starts at a break goes before it: a mark over only the CR of a CR LF stays on the CR
  (`marks::tests::typing_before_a_cr_only_mark_keeps_it`). A blank Find what returns before
  Purge clears anything (`FindReplaceDlg.cpp:3507-3511`, fixture SRCH-MARK-06). Marker 20 is
  Zed's bookmark; Clear all marks with Bookmark line deletes every bookmark of a line, two that
  a join put on one included (`:4869-4875`, `Document.cxx:497-501`). Zed keeps bookmarks for
  files only, so Bookmark line bookmarks nothing in an untitled document (an exception:
  Notepad++ adds marker 20 to any document, `:3733-3745`; recorded in the portability ledger).
  App tests: `find_window::tests::mark_all_marks_bookmarks_and_purges`,
  `copy_marked_text_and_jump_find_mark_style`, `marks::tests::joined_runs_mark_text_typed_at_the_join`,
  `clear_all_marks_removes_every_bookmark`, `copy_keeps_marks_inside_a_crlf`.

## SRCH-STYLE-1 — Token styles and jumping between marks

- Style all occurrences of token, styles 1 to 5 (`IDM_SEARCH_MARKALLEXT1`…`5`,
  `NppCommands.cpp:1721-1745`): the selected text, or the word at the caret when nothing is
  selected (`getSelectedTextToWChar(true)`, `ScintillaEditView.cpp:2861-2872`), searched by
  `FindReplaceDlg::markAll` (`:3321-3332`). That search is Normal mode over the whole text
  (`:3418-3422`), with the Mark All match case and whole word preferences
  (`_markAllCaseSensitive`, off, and `_markAllWordOnly`, on, `Parameters.h:775-776`), read from
  `config.xml`'s `MarkAll` `matchCase` and `wholeWordOnly` (`Parameters.cpp:6270-6273`). Each
  match fills indicator 25 to 21 (`ProcessMarkAllExt`, `:3752-3761`). Unlike Mark All, there is
  no purge and no status.
- Style one token (`IDM_SEARCH_MARKONEEXT1`…`5`, `:1748-1779`) fills the selection, or the word
  at the caret (`SCI_WORDSTARTPOSITION`/`SCI_WORDENDPOSITION` with word characters only), when
  it is not empty.
- Clear style 1 to 5 (`IDM_SEARCH_UNMARKALLEXT1`…`5`, `:1781-1801`) clears that indicator
  everywhere. Clear all styles (`IDM_SEARCH_CLEARALLMARKS`, `:1853-1861`) clears the five, and
  never the Mark tab's indicator 31.
- Jump down and Jump up, styles 1 to 5 and the Mark tab's "Find style"
  (`IDM_SEARCH_GONEXTMARKER1`…`5`, `_DEF`, `:1803-1851`) run `goToNextIndicator` and
  `goToPreviousIndicator` with wrapping (`Notepad_plus.cpp:6045-6143`, `Notepad_plus.h:653-654`).
  From the caret, they select the next run of the indicator, or the previous run with the caret at
  its start, wrapping at either end. A single run from 0 to one before the end counts as nothing
  to jump to; that is Notepad++'s pre-condition, kept as written.
- Copy Styled Text, styles 1 to 5 and all styles (`IDM_SEARCH_STYLE1TOCLIP`…`5`,
  `IDM_SEARCH_ALLSTYLESTOCLIP`, `:1863-1891`), uses SRCH-MARK-2's copy. With all styles, the runs
  of the five come sorted by start, and a run in two styles is copied twice.
- Tests: `jump_wraps`, `token_styles_mark_every_occurrence`, `copy_styled_separators` in
  `crates/npp_core/src/search/marks.rs`. The app's (`crates/tessera/src/marks.rs`, the 32 menu
  commands in `commands/search.rs`): `style_all_token_marks_every_view` (the caret's word
  selected, every editor of the document painted, one opened later too, Clear all Styles leaving
  indicator 31), `jump_wraps` (both ends, the caret at the run's start after Jump Up) and
  `copy_styled_separators` (the view's CR LF bytes, all styles sorted with `----`).

## SRCH-STAT-1 — Status line

The dialog has its own status line. `setStatusbarMessage` (`:4433–4484`) shows text only while the
dialog is visible, and indents it by one space unless it already starts with one. Its third
argument, the reason, becomes the line's tooltip (`_statusbarTooltipMsg`, `:4435-4441`); Tessera
shows it on hover over the line. App test: `find_window::tests::status_reason_is_the_tooltip`.

| Status | Colour (stylers default, `stylers.model.xml:2004–2006`) | Side effect |
|---|---|---|
| `FSNotFound` | "Find status: Not found" `FF0000` | beep unless `muteSounds` |
| `FSMessage` | "Find status: Message" `0000FF` | — |
| `FSEndReached`, `FSTopReached` | "Find status: Search end reached" `008000` | — |
| `FSNoMessage` | clears the text | — |

Dark mode draws each status colour through `HLSColour::toRGB4DarkMod` and the rest in the dark-mode text colour (`:5560–5584`). The colours become theme-driven in M4.

- Scope suffix (`getScopeInfoForStatusBar`, `:4536–4560`): "in selected text" (In selection), else
  "in entire file" (Wrap around), else "from start-of-file to caret" (up), else "from caret to
  end-of-file". It reads `_options`: the dialog's own Find Previous, Find Next and Shift+Return
  switch its direction for the search (`:2119-2137`, restored at `:2171-2172`), so their failure
  names the direction searched; Find Next and Previous from the menu search a copy
  (`NppCommands.cpp:1617`) and name the dialog's direction, as does Find (Volatile). App test:
  `find_window::tests::not_found_names_the_direction_searched`.
- Not found (`setStatusMessageNotFound`, `:4501–4516`): "Find: Can't find the text \"…\"" + space +
  scope. Notepad++ doubles `&` (a Win32 label mnemonic escape), then cuts anything longer than 32
  units to its first 28 + "...". Tessera cuts at the same place on the doubled text and displays
  each `&&` as `&`.
- Not-found reason (tooltip): "The given occurrence cannot be found. You may have forgotten to check
  \"Wrap around\" (to ON), \"Match case\" (to OFF), or \"Match whole word only\" (to OFF)." (`:71`).
  It appears unless Wrap around is on and both Match case and Match whole word are off, reading the
  dialog's options, not the search's.
- Count (`IDCCOUNTALL`, `:2605-2645`): "Count: 1 match" or "Count: N matches" (N grouped as
  `commafyInt`, SRCH-MAC-1) + space + scope, as an `FSMessage`; the reason is the not-found one
  for 0 outside the most lax options, else the empty-string one once a Count or Mark All of the
  session found a zero-length Regex match (`:3785-3788`). Invalid regex: "Find: Invalid Regular
  Expression" as `FSNotFound`, Boost's message as the tooltip (`:4486-4499`). Model:
  `npp_core::search::status`, tests there; `Searcher::count` reports the zero-length match. App
  test: `find_window::tests::count_names_scope`.

## SRCH-HIST-1 — History

- Adding text (`addText2Combo`, `:74–85`): empty text is ignored. An existing entry that matches
  case-insensitively (`CB_FINDSTRINGEXACT`) is removed, and the new text is inserted first and
  selected, so typing `Foo` replaces `foo`.
- Model: `npp_core::search::status::add_to_history`, test `history_replaces_ignoring_case`.
- Recall: Notepad++'s Find what is a drop-down combo box over the list. Tessera's field has no
  list; Down and Up step to the entry after or before the one equal to the field's text ignoring
  case, the newest when none is, and stop at either end (Win32 combo-box behavior, a SRCH-MAC-1
  decision, not Notepad++ source). Recalling does not reorder; the search that follows does.
  Model: `status::recall`, test `recall_steps_through_the_history`; app test
  `find_window::tests::arrows_recall_the_history`. A clickable drop-down list is not built.
- Lists are unbounded in memory. Saving (`saveComboHistory`, `:521–553`) keeps the first
  `nbMaxFindHistory*` entries, skips entries of 2,048 units or more (`FINDREPLACE_MAXLENGTH2SAVE`,
  `FindReplaceDlg.h:50`), and puts an empty first entry for Replace with and Filters when their
  field is empty.
- Loading (`fillComboHistory`, `:490–508`) adds the entries in reverse order and selects the first,
  except when the first entry is empty: then the field stays empty.
- Persistence (SRCH-HIST-2). The dialog is created from `<FindHistory>` as `fillFindHistory`
  does (`:402-488`): its boxes, mode, the Find in Files boxes and the four combo boxes (Find what,
  Replace with, Filters and Directory, each with Down and Up recall). Filters and the trimmed
  Directory join their lists on Find All and Replace in Files (`addText2Combo`, `:2394`, `:2409`).
  Before the exit write (`NppBigSwitch.cpp:3019-3021`) `saveFindHistory` (`:510-519`) writes the
  attributes and lists back into `config.xml`, and only once the dialog was created that
  session; the caps and `regexBackward4PowerUser` are written as read. The incremental bar's
  three boxes are written as each changes (`:6566-6579`), whether or not the dialog was opened
  (`find_window::incremental` and `set_incremental`, for the bar in `incremental.rs`). The
  reader's clamps and the attribute order are `npp_core::formats::config`'s; the dialog's terms
  are `npp_core::search::settings`. With `fifFilterFollowsDoc`, opening the dialog sets Filters
  to the document language's extensions (`setFindReplaceFolderFilter`, `Notepad_plus.cpp:7222-7255`,
  `NppCommands.cpp:1571`); a user-defined language gives `*.*` (an exception: the highlighter
  does not hand out a UDL's `ext`). `fifProjectPanel1..3` are the Find in Projects boxes
  (SRCH-FIP-1). Tests: `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`,
  `the_filter_follows_the_document`; `npp_core::search::settings::tests::*`.

## SRCH-CFG-1 — Settings and their defaults

`config.xml` holds them (`npp_core::search::settings`); the Find window reads `<GUIConfig
name="Searching">` at each use, as Notepad++ reads `NppGUI`, and `monospacedFontFindDlg` once
when the dialog is created (Courier New in Find what alone, `setMonospaceFont`, `:1472-1482`,
drawn as Menlo). Preferences > Searching (`preference.rc:432-453`) writes them. With
`fillDirFieldFromActiveDoc`, opening the dialog sets Directory to the working folder
(`Notepad_plus.cpp:7217-7220`): the active document's existing folder, the last used folder
(`openSaveDir` 1) or the user's (`openSaveDir` 2). With `findDlgAlwaysVisible`, Find All and
Find in Files leave the dialog open after a hit (`Notepad_plus.cpp:2394-2397`, `:2492-2495`).
Tests: `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`.

`<FindHistory>` (`Parameters.h:1155–1199`; caps `Parameters.cpp:78–81`):

| Attribute | Default | Range |
|---|---|---|
| `nbMaxFindHistoryPath`, `…Filter`, `…Find`, `…Replace` | 10 each | caps 30, 20, 30, 30 |
| `matchWord`, `matchCase` | no | — |
| `wrap`, `directionDown` | yes | — |
| `fifRecuisive` (sic), `fifInHiddenFolder`, `fifProjectPanel1..3`, `fifFilterFollowsDoc` | yes, no, no, no | M3b |
| `searchMode` | 0 normal | 0–2 (extended 1, regex 2) |
| `transparencyMode`, `transparency` | 1 on losing focus, 150 | 0–2, 1–200 |
| `dotMatchesNewline`, `isSearch2ButtonsMode`, `regexBackward4PowerUser` | no | — |
| `bookmarkLine`, `purge` | no | — |
| `incrementalMatchCase`, `incrementalHighlightAll`, `incrementalCount` | no, no, yes | M3c |

`<GUIConfig name="Searching">` (`Parameters.cpp:6975–6998`, defaults `Parameters.h:787–796`):

| Attribute | Default | Range |
|---|---|---|
| `monospacedFontFindDlg` | no | — |
| `fillFindFieldWithSelected`, `fillFindFieldSelectCaret` | yes, yes | — |
| `findDlgAlwaysVisible` | no | M3b |
| `confirmReplaceInAllOpenDocs` | yes | M3b |
| `replaceStopsWithoutFindingNext` | no | — |
| `inSelectionAutocheckThreshold` | 1024 | 0–1024 (outside → default) |
| `fillFindWhatThreshold` | 1024 | 1–16383 (outside → default) |
| `fillDirFieldFromActiveDoc`, `incrementalSearchBarAtTop` | no, no | M3b, M3c |

Reading a legacy `stopFillingFindField` sets both fill options to `stopFillingFindField == "no"`
before the new attributes are read.

`replaceStopsWithoutFindingNext` and `confirmReplaceInAllOpenDocs` also have checkboxes on the
Replace tab (`:435–436`, `:2347–2351`, `:2510–2514`), which write the setting directly.

## SRCH-INC-1 — Incremental search bar

`FindIncrementDlg::run_dlgProc` (`FindReplaceDlg.cpp:6448-6677`); model:
`npp_core::search::incremental`.

- Every search is Normal mode, wrapping, never whole word, with the bar's Match case
  (`:6597-6601`). Typing searches from the selection start (up: from its end), so each letter
  lengthens the match in place (`FirstIncremental`, `:3036-3048`). Next and Previous search from
  the selection start + 1, or up from its end − 1 (`NextIncremental`, `:3049-3060`). Return is
  Next, Shift+Return Previous; F3 and Shift+F3 in the bar too (`:6542-6563`): the keys of Find
  Next and Find Previous, whichever they are, reach the bar as `IDM_SEARCH_FINDNEXT` and
  `FINDPREV` and are its own Next and Previous, never the menu's Find Next (`:6552-6563`), and are
  not recorded in a macro. Deviation: a menu click while the field has the focus does the same,
  where Notepad++ sends it to the main window. Test: `incremental::tests::f3_in_the_bar_is_the_bars_next`.
- An empty field finds nothing and reports found, so the status is empty (`:2975-2979`). Not found
  leaves the selection and turns the field red (`:6453-6479`). When Match case turns the selected
  match into none, the selection collapses to its start (`:6638-6642`).
- Count (`:6614-6633`): the matches over the whole text, kept until the text, Match case or Count
  changes, and the found match's number among them. The status (`setFindStatus`, `:6701-6764`)
  is "nth/total" with the user's digit grouping. Wrapping adds " - Reached end of page, continued
  from top" or " - Reached top of page, continued from bottom" (alone without counts). Not found
  shows "Phrase not found".
- Highlight all (`markSelectedTextInc`, `:6679-6699`) is repainted on typing, on Match case and on
  its own toggle. It marks the selected text's matches over the whole text
  (`markAllInc`, `:3335-3339`), not the typed text's, and clears when the field is empty or the box
  is off. Next and Previous leave it. Escape clears it and the counts (`:6535-6540`).
- The counts are dropped while the bar shows, after an edit to its document
  (`NppNotification.cpp:75-80`) or a switch to another document (`Notepad_plus.cpp:7093-7095`):
  `reInitCount` (`FindReplaceDlg.h:600-606`) clears the counted matches and, when there were any,
  empties the status (`FSResetCount`, `FindReplaceDlg.cpp:6747-6749`); the next search counts
  again.
- Search > Incremental Search (`IDM_SEARCH_FINDINCREMENT`, `NppCommands.cpp:1584-1599`) puts
  the selected text, if any, in the field, which searches it (`setSearchText`'s `WM_SETTEXT`,
  `FindReplaceDlg.h:590-592`), and shows the bar with the field focused and its text selected
  (`display`, `:6432-6446`). In the app (`crates/tessera/src/incremental.rs`) the bar is a
  toolbar item of each pane, below the document unless config.xml's `Searching
  incrementalSearchBarAtTop` puts it above (`Notepad_plus.cpp:807`, `:2772`); the vendored
  pane's `ToolbarAtBottom` moves the toolbar, which holds only the bar. Its ˄/˅ button
  (`IDC_GOUPDOWN_TOGGLE_BUTTON`, `FindReplaceDlg.cpp:6525-6532`) flips the field. Deviation:
  Notepad++'s rebars span the window, where each pane here has its own bar. The field turns
  red when nothing is found; the highlight is "Incremental highlight all" (`bgColor 0080FF`,
  `stylers.model.xml:2012`) on the document's active editor. The three boxes are
  `<FindHistory>`'s `incrementalMatchCase`, `incrementalHighlightAll` and `incrementalCount`
  (`:6507-6509`): each pane's bar takes them when it shows and a click on one writes it
  (`:6566-6579`).
- Tests: `npp_core::search::incremental::tests::typing_moves_selection`, `highlight_all_counts`,
  `match_case_off_to_on_drops_a_match_to_its_start`; app: `incremental::tests::typing_moves_selection`,
  `highlight_all_counts`, `counts_refresh_after_an_edit_or_a_tab_switch`,
  `the_bar_follows_config_xml`.

## SRCH-FINDER-1 — Search results text

`npp_core::search::finder` writes one search's block as `Finder` does; the panel puts each new
block in front of its earlier text (`beginNewFilesSearch`, `:6106-6124`). Every line ends CR LF.

- Search header (`addSearchLine`, `:5761-5781`, then `addSearchResultInfo`, `:5809-5885`,
  inserted before its CR LF): `Search "<typed text without CR and LF>" (<n> hit|hits in <f>
  file|files of <k> searched) [<mode>]`, with `selection|selections` when the search ran on a
  selection. Mode is `Normal`, `Extended` or `RegEx` (`RegEx.` with ". matches newline"), then
  `: Case`, `: Word` or `: Case/Word`. Line Filter Mode appends ` - Line Filter Mode: only display
  the filtered results`. The three counts are grouped by the locale (`commafyInt`, see
  SRCH-MAC-1); `f` counts documents with at least one hit, and `file` is singular only for 1.
- File title (`addFileNameTitle`, `:5783-5797`, `addFileHitCount`, `:5799-5807`): two spaces,
  the full path (or the untitled name), ` (1 hit)` or ` (<n> hits)` with no grouping. A document
  without hits gets no title. Hits count matches, not lines.
- Found line (`processRange`, `:3602-3649`, `foundLine`, `:5887-5966`): tab, `Line `, the line
  number right-aligned to the document's line count (`nbDigitsFromNbLines`,
  `MISC/Common/Common.cpp:1549-1569`), `: `, the line's text without its line end. Lines are cut
  by Scintilla's default line ends (CR LF, CR, LF).
- Long lines: the line is read up to 2044 bytes (`:3623-3627`; its UTF-16 length is the converted length, `getSizeW`, `MISC/Common/Common.h:71`, `:100-120`); a result line of 2048 bytes or
  more is cut at 2041, backed off to a character start, and ends ` ...` (`:5949-5959`).
- Segments (the lexer's `SearchResultMarkingLine`): the hit's byte ends are converted to UTF-16
  only when both fall in the part read (`Common.cpp:502`), moved past the prefix, and converted
  back to UTF-8 only when both are below the result line's UTF-16 length (`Common.cpp:581`);
  otherwise they keep their earlier units. A hit across the line end therefore paints through
  the CR LF, and one past the read part keeps byte offsets that point past the cut text.
- One entry per found line (`showOnlyOneEntryPerFoundLine`, default on, `Parameters.h:744`): a
  further hit on the same line adds its segment to that line's entry, unless the line was cut
  and the segment ends at or past 2048, which writes the line again (`:5934-5943`).
- Styles (`ColouriseSearchResultLine`, `lexilla/lexers/LexSearchResult.cxx:58-107`): a line starting
  with a space is a file title, with a tab a found line, else the search header. A found line is
  default up to its first digit, line number up to `:`, then each segment that starts inside the
  line is a hit (to the line's end if it ends past it), the rest default.
- Unverified until a Windows oracle runs: how `MultiByteToWideChar` replaces a character the
  2044-byte read splits (it only changes the UTF-16 length a guard compares with; the cut text
  never shows it). Open point for the Tessera half: for an ANSI document Notepad++ reads 2044
  code-page bytes, while Tessera's view holds UTF-8.
- Find All (`processAll(ProcessFindAll)`, `:3341-3420`): the whole document (`isEntire`), or
  with In selection the main selection unless it covers the document (`findInCurrentFile`,
  `Notepad_plus.cpp:2502-2531`); zero-length matches are hits. Find All in All Opened
  Documents searches each open buffer once, whole, In selection ignored (`findInOpenedFiles`,
  `Notepad_plus.cpp:2403-2499`); `searched` counts them. An invalid regex stops the search, the
  block is still written and the status line shows the error. With a hit the dialog hides
  (`findDlgAlwaysVisible` off) and the panel takes the focus; with none the panel is shown and
  the dialog keeps it (`findAllIn`, `:3990-4002`).
- Navigation: Enter opens the occurrence whose segment holds the caret, ends included, else the
  line's first (`gotoFoundLine(0)`, `:640-685`), and selects its segment in the panel, cut at the
  line end (`FinderProc`, `:5038-5056`). Next and Previous Search Result
  (`IDM_SEARCH_GOTONEXTFOUND`, `GOTOPREVFOUND`, `NppCommands.cpp:1671-1681`) walk occurrence by
  occurrence inside the caret's search only, wrapping there and skipping titles
  (`gotoNextFoundResult`, `:903-1085`, `getCurrentPosInLineInfo`, `:815-879`,
  `anchorWithNoHeaderLines`, `:881-901`). Both go through the funnel (CMD-FUNNEL-1), and a macro
  being recorded keeps no step for them, as in Notepad++: neither is in the list of recorded
  commands (`NppCommands.cpp:4417-4612`) and `gotoNextFoundResult` moves with `SCI_SETSEL`
  (`:959`), which Scintilla does not record. Test:
  `results::tests::search_result_keys_run_through_the_funnel_unrecorded`. Search Results Window (`IDM_FOCUS_ON_FOUND_RESULTS`,
  `:1683-1690`) focuses the panel, or the document when the panel has the focus.
- Tessera half (`crates/tessera/src/results.rs`): a bottom dock panel with a read-only editor
  over the block text (its CR LF shown as Zed's line breaks; columns are unchanged). A
  double-click opens the hit under the click as Enter does: from the caret the first click put
  there, read before the second press makes the editor select a word and move its caret to the
  word's end (`SCN_DOUBLECLICK` sets the caret at the clicked position, `:592-597`; on
  "foofooZ" the second "foo" opens, `results::tests::double_click_opens_the_hit_under_the_click`).
  Next and Previous Search Result carry their own action type
  (`menus::NppOnResults`), handled only while the panel holds a search, so their menu items are
  disabled before the first one, from the floating Find window too, which forwards them only
  then (`Notepad_plus.cpp:700-701`). Exceptions: the `searchResult` styles (per-file group colours)
  and folding of search and file headers are not done yet; Search Results Window does nothing
  until a search has run.
- `FinderConfig` (`Parameters.cpp:6505-6512`): the panel starts with
  `wrappedLines` (Zed's soft wrap at the editor's width) and `purgeBeforeEverySearch` as the
  Finder is made (`FindReplaceDlg.cpp:3919-3925`); its right-click menu has Notepad++'s two
  configuration items, Word wrap long lines and Purge for every search (`:6366-6383`), which
  write them (`:6001-6027`); its other items are not built. A purging panel empties before each
  search (`:3950-3953`). `showOnlyOneEntryPerFoundLine` is read at each search (`:5894`). With
  `FiF_ignoreunsavedChangesInOpenedFiles`, Find in Files and Replace in Files read every file
  from disk, open ones too (`Notepad_plus.cpp:2108`, `:2216`); Preferences > Searching has both
  boxes. Tests: `results::tests::finder_config_applies_and_is_written`,
  `find_in_files::tests::ignoring_unsaved_changes_reads_open_files_from_disk`.
- Fixtures: `finder_text_matches_format` and its neighbours in `crates/npp_core/tests/finder.rs`
  (source-derived); `next_found_result_walks_the_caret_search`,
  `enter_takes_the_hit_under_the_caret` there; `results::tests::*` in the app
  (`finder_text_matches_format`, `enter_opens_hit`, `next_and_previous_search_result`,
  `find_all_in_open_documents_counts_each_document`, `double_click_opens_hit`,
  `search_result_commands_wait_for_a_search`).

## SRCH-FIF-1 — Find in Files filters and folder walk

`npp_core::search::filters` is the pure half; Tessera's walker supplies the listing.

- Field: the Filters text, at most 511 UTF-16 units (`GetDlgItemText` into 512, `:2389-2395`),
  cut at white space by `cutString` (`Parameters.cpp:806-829`, classic-locale `isspace`: space,
  tab, LF, VT, FF, CR). `;` does not split it. No pattern gives `*.*`, which also replaces the
  field's text; if every pattern starts with `!` (a lone `!` included), `*.*` goes first
  (`getAndValidatePatterns`, `:4368-4380`, `allPatternsAreExclusion`,
  `MISC/Common/Common.cpp:1123-1135`).
- Files (`matchInList`, `Common.cpp:1083-1100`) match on their **name**: a pattern of `!` plus at
  least one unit excludes, and wins wherever it stands; a lone `!` is an inclusion of the name
  "!". Folder rules `!\x` and `!+\x` are also tried as file exclusions and match no name.
- Folders (`matchInExcludeDirList`, `Common.cpp:1102-1121`) are only ever excluded: `!+\spec`
  (more than 3 units) at every level, `!\spec` (more than 2) only at level 1, the searched
  folder's own children (`getMatchedFileNames` starts at level 0 and adds 1 on entry,
  `Notepad_plus.cpp:1944-1946`).
- Walk (`getMatchedFileNames`, `Notepad_plus.cpp:1944-1995`): entries in listing order, each
  sub-folder walked where it is reached. A folder is skipped if hidden and "In hidden folders" is
  off, if "In all sub-folders" is off, if it is `.` or `..`, or if a folder rule excludes it.
  Hidden **files** are searched. Notepad++ lists with `FindFirstFile`, so its order is the file
  system's (NTFS sorts names case-insensitively); Tessera's walker decides the macOS order and
  the macOS meaning of hidden (open points for ticket 9).
- `PathMatchSpec` is Windows', not Notepad++'s. Tessera models it on Wine's `PathMatchSpecW`:
  `*.*` matches every name; otherwise a `;`-separated list of masks, leading spaces dropped,
  `*` any run, `?` one UTF-16 unit (a supplementary character takes two, as in Wine's
  `path_match_maskW`), other characters compared after simple upper-casing. Its
  case folding, `*.*` and `;` handling, and which non-ASCII white space `isspace` splits on are
  unverified until a Windows oracle runs.
- Fixture: `filters_exclude` and its neighbours in `crates/npp_core/tests/filters.rs`
  (source-derived except the `PathMatchSpec` cases).
- Tessera half (`crates/tessera/src/find_in_files.rs`, M3 ticket 9), deciding the open points:
  the listing is sorted by name ignoring case (as NTFS lists); hidden means a name starting with
  `.` or `UF_HIDDEN` on the entry itself; a symbolic link to a folder is entered, as Notepad++
  enters every entry with `FILE_ATTRIBUTE_DIRECTORY`, junctions and folder links included
  (`Notepad_plus.cpp:1957-1972`), except a link to a folder already being walked (the chosen
  folder or one between it and the link), which Notepad++ would walk until the path is too
  long (an exception). A link to a file is read, so Find in Files searches its target.
  Find in Files (`FindReplaceDlg.cpp:2386–2414, 3975–3990`; `Notepad_plus.cpp:2266–2273`)
  visits each folder identity (device and inode) once, including aliases.
  Unlike 64-bit Notepad++ (which streams search input and applies the 2 GiB size check only to
  32-bit builds, `ScintillaComponent/Buffer.cpp:2376–2412`), Tessera skips files above its
  unapproved document-open limit and counts them with the other unreadable files in the total.
  The chosen folder is opened once (`safe_save::Folder::open`, `O_DIRECTORY`, links in the path the
  user gave followed and the path canonicalized by that one open), and the walk goes down from
  that descriptor, one `openat(O_DIRECTORY|O_NOFOLLOW)` per folder; a link to a folder is
  opened through and marked linked. Each file is read from its folder's descriptor
  (`openat(O_NOFOLLOW|O_NONBLOCK)` and `fstat`; a search follows a link at the name). Nothing is
  resolved by path once the walk has started, so a chosen folder swapped for a link meanwhile
  changes nothing the walk reads or writes
  (`find_in_files::tests::a_root_swapped_for_a_link_after_the_walk_starts_is_not_written_through`).
  Replace in Files never writes a file reached through a link, at its name or as any folder
  under the chosen one (data safety, an exception): it writes with `safe_save::Folder::write`,
  through the folder's descriptor and against the read's binding (the folder's identity and the
  file's), and only while every folder between it and the chosen one is still the entry of its
  name in the one above, so a folder moved away after the read is refused even when a link puts
  it back on the old path (`a_folder_relocated_after_its_read_is_not_written`,
  `a_folder_swapped_for_a_link_is_not_written_through`). That last check and the write are two
  calls; a folder moved between them is written where it now is (a limit).
  Each skipped file is named in the status line (`Skipped (link): …`). Each file is searched whole
  (`isEntire`, `findInFiles`, `Notepad_plus.cpp:2266-2400`): an open one in its buffer, any
  other through `npp_core::search::files` on bytes read through the walk's descriptors and loaded
  as opening it would; a file that does not load is skipped (an exception) but counted:
  `searched` counts every file the filters matched, as `filesCount` does
  (`Notepad_plus.cpp:2300`, `:2380`).
  Notepad++ uses an eligible open buffer when it reaches that file (`Notepad_plus.cpp:2323–2335`).
  For Normal and Extended modes, Tessera captures the open buffers' text and line endings when
  Find All starts. The walk matches them by device and inode and searches the first usable
  snapshot on the worker. If the same file appears under several paths, each path gets its
  own result block from the same search. With no usable snapshot, the worker reads the file
  from disk, once per device and inode for the whole search, every path of it sharing that
  read's result. The result is kept under the device and inode of the file the read opened, never
  those of the listing's earlier look, so a name swapped in between cannot file one file's hits
  under another. A file without a hit is dropped as soon as it is searched, as the panel shows
  none (`finder_block`), and a file with hits keeps only the lines its hits name, never the whole
  view (`HitLines::extract`). So what a search holds grows with its hits, not with the files or the
  names a folder lists (security audit run 2, `every-view-retained-without-aggregate-bound`;
  `find_in_files::tests::the_walk_keeps_no_file_without_a_hit_and_reads_each_file_once`). Regex searches use the open buffer's existing
  search engine to retain Scintilla's empty-match continuation
  (`scintilla/src/Document.cxx:2358–2367`, `boostregex/BoostRegExSearch.cxx:319–326`).
- Replace in Files (`replaceInFilelist`, `Notepad_plus.cpp:2069-2170`), after "Are you sure?"
  (`replaceInFilesConfirmCheck`, `FindReplaceDlg.cpp:5645-5663`): an open document is replaced
  in its buffer as one Undo and saved when something changed (`saveBuffer`,
  `Notepad_plus.cpp:2108-2140`), through M1's document path (`Documents::apply_view_edits`) and
  its own save rules, which end in `safe_save`. A walked file is an open document when it is the
  file a document shows (device and inode, links followed), whatever path reached it, a folder
  link included; the status line names each one replaced (`Open document: …`), and Find in
  Files searches it in its buffer under the walked name
  (`find_in_files::tests::replace_edits_an_open_document_reached_through_a_link`). Any other file is written with `safe_save::Folder::write`
  against the binding of the very file read, so a file changed in between is not overwritten.
  A file that does not load back to its own bytes (`Loaded::lossless`), or whose replacement
  its code page cannot hold, is never rewritten (data safety, an exception: Notepad++ saves
  what it decoded). A replacement the code page lacks is config.md CFG-DEV-11: the file stays
  byte-identical and the status line lists it, `Not replaced: <path> (the replacement cannot be
  written in its encoding)` (`files::a_replacement_the_code_page_cannot_hold_is_not_written`,
  `find_in_files::tests::a_file_whose_code_page_lacks_the_replacement_is_not_replaced`).
  Order: the files no document shows are replaced first, in walk order, off the UI thread, then
  the open documents the walk reached, in their buffers; Notepad++ handles each file where the
  walk reaches it (`Notepad_plus.cpp:2102-2150`). A failure on disk stops the walk and leaves the
  open documents untouched.
  Status: `Replace in Files: 1 occurrence was replaced.` or `… <n>
  occurrences were replaced.` (`:2158-2166`).
  Limit, a rewrite in place: the binding a write is checked against is the folder's and the
  file's device and inode, so another program that rewrites a file's bytes in place, keeping
  its inode, between Replace in Files' read and its write is not seen, and its bytes are
  replaced by the ones Replace in Files computed from the earlier read. This is ADR 0018's
  Limit 1 ("A rewrite in place … keeps its inode, so identity cannot see it, and the save
  overwrites that program's bytes"; stated on `feat/m2-lifecycle` at 916434f), which M2 ticket
  5's modification-time check owns. Notepad++ has the same window and no check at all: it loads
  the file, replaces in the buffer and saves over it (`Notepad_plus.cpp:2112-2139`).
- A walked file is decoded as opening it would, with `DetectEncoding` read when the search
  starts: `no` keeps uchardet off for Find and Replace in Files too, since
  `loadFileContentForSearch` (`Buffer.cpp:2376`) fills through `copyFileContentToScintilla`,
  whose detection runs only `if (nppGui._detectEncoding …)` (`:2266-2267`)
  (`find_in_files::tests::detect_encoding_no_is_honored`).
- Replace All in All Opened Documents (`replaceInOpenedFiles`, `Notepad_plus.cpp:1321-1425`):
  asked first (`confirmReplaceInAllOpenDocs`, on), each open buffer once, whole, one Undo each,
  read-only ones skipped, nothing saved; status `Replace in Opened Files: …`.
- The walk runs on a background thread, file by file as it reaches them. A folder is open only
  while the walk is inside it, so the descriptors held are the folders from the searched one
  down to the current file, and a tree with more folders than the open-file limit (MAC-FD-1) is
  walked whole (`find_in_files::tests::the_walk_keeps_open_only_the_folders_above_the_file_it_is_at`).
  A folder that cannot be listed is skipped, as Notepad++ skips one `FindFirstFile` cannot list
  (`Notepad_plus.cpp:1952-1953`), and Tessera logs it
  (`find_in_files::tests::a_folder_that_cannot_be_listed_is_skipped_and_the_walk_goes_on`).
- Tests: `npp_core/tests/files.rs` (`cp1252_file_is_found`, `replace_keeps_the_file_format`,
  `lossy_file_is_not_rewritten`) and `find_in_files::tests::*` (`filters_exclude`,
  `cp1252_file_is_found`, `replace_writes_through_safe_save`, `lossy_file_is_not_rewritten`).
  Not done yet: the replace progress window.

## SRCH-FIP-1 — Find in Projects

- The tab (`FINDINPROJECTS_DLG`, `ScintillaComponent/FindReplaceDlg.cpp:362-368`) shows Find
  what, Replace with, Filters and three boxes, Project Panel 1-3, where Find in Files shows
  Directory and its folder boxes (`enableFindInFilesControls`, `:4298-4360`). Its buttons are
  Find All and Replace in Projects.
- The boxes are `<FindHistory>`'s `fifProjectPanel1..3`, read when the dialog is created
  (`fillFindHistory`, `:420`). A click sets the option and the history together
  (`:2884-2906`), and the exit write saves them (SRCH-CFG-1).
- A box is enabled while its panel is shown, as its View menu item is checked. Each
  activation of the dialog clears the box of a panel that is not shown, in the history too
  (`enableProjectCheckmarks`, `:4896-4931`, called from `WM_ACTIVATE` at `:1908`).
- Find All and Replace in Projects are enabled, and act, only while a checked panel is shown
  (`:2424-2432`, `:2902-2904`, `enableFindInProjectsFunc`, `:5480-5494`).
- The files are each checked and shown panel's, panel 1 first, project after project in tree
  order (`createFilelistForProjects`, `Notepad_plus.cpp:2023-2045`; `enumWorkSpaceFiles`,
  `WinControls/ProjectPanel/ProjectPanel.cpp:500-531`). A file is kept when its name passes
  Filters (`matchInList`, SRCH-FIF-1), and a file in two panels is searched twice.
- Find All searches that list as Find in Files searches a folder's (`findInProjects` and
  `findInFilelist`, `Notepad_plus.cpp:2275-2400`): the same options, open documents in their
  buffers, the same results block and status. Replace in Projects asks "Do you want to
  replace all occurrences in all documents in the selected Project Panel(s)?"
  (`replaceInProjectsConfirmCheck`, `:5665-5675`), then replaces as Replace in Files does
  (`replaceInProjects`, `Notepad_plus.cpp:2065-2074`), through `safe_save`, with the same
  `Replace in Files: …` status.
- Each file is read from its folder, opened once by its path. A file whose folder does not
  open is left out of the count; Notepad++ counts it as searched.
- A Project panel's workspace menu has Find in Projects... (`IDM_PROJECT_FINDINPROJECTSWS`,
  `ProjectPanel.cpp:280`, `:1159-1163`). It opens the tab with that panel alone checked
  (`NPPM_INTERNAL_FINDINPROJECTS`, `NppBigSwitch.cpp:548-559`; `setProjectCheckmarks`,
  `:4933-4960`).
- Test: `find_in_files::tests::find_in_projects_searches_the_checked_panels`.

## SRCH-CHAR-1 — Find Characters in Range

Search > Find Characters in Range… (`IDM_SEARCH_FINDCHARINRANGE`, `NppCommands.cpp:1908`) opens
`FindCharsInRangeDlg` (`WinControls/FindCharsInRange/FindCharsInRange.cpp`, a bare `:<line>` in
this section). `npp_core::search::chars_in_range` is the pure half.

- Choices (`findCharsInRange.rc`, `WM_INITDIALOG` `:27-42`): Non-ASCII characters (128–255), the
  default; ASCII characters (0–127); Custom range, two fields of at most three digits
  (`EM_LIMITTEXT 3`, `ES_NUMBER`) filled with 0 and 255 and enabled only with that choice.
  Direction Down by default; Wrap around unchecked by default (the handler's `isWrap = true` is
  overwritten by `getDirectionFromUI`, `:138`, `:212-216`).
- Range check (`getRangeFromUI`, `:218-253`): a blank custom field, a value over 255 or a start
  past the end shows "You should type between 0 and 255." ("Range Value problem") and searches
  nothing.
- Search (`findCharInRange`, `:156-210`) runs on the document's **bytes**: down from the caret,
  up from the byte before it; with Wrap around, the whole document again from its far end. The
  first byte within the range is selected alone, anchor before and caret after it down, the
  reverse up (`SCI_SETSEL`, `:206`; Scintilla does not move either end off a character,
  `scintilla/src/Editor.cxx:657-671`). A UTF-8 character of two bytes is therefore found twice,
  once per byte. Not found does nothing: no message, no beep. A caret past the end finds nothing
  (`:161-162`).
- In the app (`crates/tessera/src/chars_in_range.rs`, M3 ticket 11) the dialog is a workspace
  modal (an exception: Notepad++'s is modeless), Return is Find and Escape Close. Zed cannot hold
  a selection end inside a character, so the byte found is selected with the rest of its
  character, and a CR or LF with the rest of its CR LF, in the search's direction
  (`chars_in_range::widen`, an exception): a two-byte character is found once, not once per
  byte. The scan runs on the view's UTF-8 bytes for every document, as Notepad++'s does: it
  transcodes an ANSI file to UTF-8 when it loads it, so Scintilla's document holds UTF-8
  (`Buffer.cpp:2329-2336`), and every choice, a custom range included, finds the same bytes in
  both; only the whole-character selection above differs. The range fields are editable only
  with Custom range and hold at most three characters (`EnableWindow`, `EM_LIMITTEXT`,
  `FindCharsInRange.cpp:31-40`, `:98-111`). A custom field that is not a number is
  `GetDlgItemInt`'s failure.
- Fixture: `non_ascii_range_wraps` and its neighbours in `crates/npp_core/tests/chars_in_range.rs`
  (source-derived), `widen_selects_the_whole_character`; app: `chars_in_range::tests::non_ascii_range_wraps`,
  `custom_range_is_checked`, `range_fields_are_custom_only_and_three_digits`.

## SRCH-MAC-1 — macOS adaptation

- The dialog is one floating GPUI window per app (`WindowKind::Floating`, `find_window.rs`),
  acting on the active document of the workspace window that last opened it or explicitly
  seeded Find what from its selection. Its state (options,
  Find what, history) is the session's, held apart from the window, so closing the window keeps
  it and Find Next works with the window closed; the status line is set only while the window is
  open. It shows the Find tab (Find Next, Find Previous, Count, the options) and the Replace tab
  (Replace with, with its own history and arrow recall, Replace and Replace All). Search > Find
  and Search > Replace open it on their tab (`doDialog`, `NppCommands.cpp:1556-1575`); Mark
  stays missing until ticket 6. Zed's in-document search bar and the `search` crate are not
  linked. It is not modal. Tests: `find_window::tests::*`, among them
  `search_replace_opens_the_replace_tab`.
- Regex backward message box: OK shows the Find window but does not focus the Regular expression
  radio, which the GPUI window does not have as a focusable control (an exception).
- Menus from the Find window: GPUI sends a menu item's action to the active window
  (`gpui/src/platform/app_menu.rs:351-357`, `gpui/src/app.rs:2942`), so while the Find window is
  key its root forwards the menu bar's actions to the workspace window that owns it; `NppMissing`
  is never forwarded, so missing commands stay disabled. A Zed-performed `NppCommand` (CMD-FUNNEL-1)
  that one of the window's elements handles (Select All, Cut, Copy, Paste, Undo in a field) runs
  there instead, as the funnel sends it to the focused element, and is not recorded in a macro.
  Tests: `editing_keys_edit_find_what_not_the_document`,
  `find_window_typing_and_keys_not_recorded`. A listener receives the action only as
  `&dyn Any`, so a type the menu bar sends with several values (`NppCommand`, `SelectNext`,
  `pane::ActivateItem`, `MoveItemToPaneInDirection`) is forwarded by its
  concrete type, value and all; the others by one stored value. Probe:
  `search_seams::menu_reaches_workspace_from_find_window`, which fails when a new type carries
  several values.
- Marks: six background layers under `HighlightKey::HighlightsTreeView(0..6)` (indicators 31 and
  25–21) paint together on one editor and are per editor, so every editor of a buffer is painted;
  `language_tools` and `debugger_ui`, Zed's own users of the key, are not linked. Probe:
  `search_seams::borrowed_keys_paint_six_layers`. One `Buffer::edit` call over many ranges between
  finalized transactions is one Undo: `search_seams::edit_batch_is_one_undo`.
- Return activates the default button. Shift+Return reverses the direction for that search
  (SRCH-FIND-1 step 2); Escape closes the window; Down and Up step through Find what's history.
  These are the `FindWindow` groups of the keymap's base layer (`keymap-base.json`). The menu
  keys are Notepad++'s through CMD-KEY-1 ([06-commands.md](06-commands.md)): Find ⌘F, Replace ⌃H,
  Find Next F3 and Find Previous ⇧F3 (⌘G is Go To Line, the coordinator's decision there). Inside
  the Find window, F3 and ⇧F3 are the dialog's own Find Next and Find Previous buttons on the Find
  and Replace tabs, so Find what joins the history (SRCH-HIST-1), and do nothing on the other
  tabs or for an upward regex search it refuses (`FindReplaceDlg.cpp:2093-2126`, the accelerator
  with `HIWORD` 1). Test: `f3_in_the_find_window_adds_to_the_history`. Tests:
  `cmd_f_opens_the_find_window_and_return_finds`, `search_replace_opens_the_replace_tab`.
- Transparency: with mode 1, the panel's `alphaValue` becomes `transparency / 255` when the panel
  loses key status and goes back to 1 when it regains it (`FindReplaceDlg.cpp:1884-1895`). Mode 2
  keeps it at that value. Mode 0 never changes it. These are the same values as
  `SetLayeredWindowAttributes` (`Parameters.cpp:1995–2003`); the value is the slider's position,
  so it is held within 20-200 (`:461-462`). The window's Transparency box, On losing focus and
  Always (`:2826-2864`) write `FindHistory`'s copy; the slider is a value stepped by 10 (an
  adaptation: GPUI's `ui` has no slider). Test: `transparency_follows_focus_and_the_controls`.
- Two-buttons mode (`isSearch2ButtonsMode`, `:2076-2084`): off, the tab shows Find Next (`IDOK`,
  the dialog's direction); on, ▲ and ▼ Find Next (`:1734-1735`). Its box writes the history.
- Position (`FindWindowPosition`, `Parameters.cpp:6473-6504`): the window opens where it last
  stood this session, else at the saved left and top with the saved width when the saved height
  is not 0, and centred otherwise; its height is its own (`FindReplaceDlg.cpp:379-391`). A frame
  whose title bar no screen shows is centred on the screen it overlaps or the nearest
  (`getViewablePositionRect`, `StaticDialog.cpp:173-225`, with the 28-point macOS title bar).
  The values are macOS points from the top left of the main screen, not Windows pixels, so a
  config.xml copied from Windows opens at the same numbers on a different scale (an adaptation).
  The exit write saves the frame when the window was opened this session
  (`Notepad_plus.cpp:1005-1013`). Less mode (`isLessModeOn`): the `˄` button beside the tabs
  shrinks the window to 150 points and hides the match, mode and transparency groups and each
  tab's others (`:2937-2957`, `:5289-5356`, `FindReplaceDlg.h:512-524`); `˅` restores them.
  Tests: `the_window_opens_where_it_was_and_in_its_mode`, `a_zero_height_position_opens_centred`,
  `npp_core` `a_frame_off_every_screen_is_centred_on_the_nearest`.
- The zero-length calltip is a one-line block under the match's line at its column, since Zed's
  editor has no call tip over the text (an exception: the lines below move down while it shows).
  Scintilla cancels a call tip on most key commands and on clicks (`ScintillaBase.cxx:185-201`,
  `:587`); Tessera cancels it on an edit or when the caret leaves the match, so Left and Right,
  which keep Scintilla's, cancel Tessera's (an exception).
- `FSNotFound` beeps with `NSBeep` unless `MISC`'s `muteSounds` is `yes`
  (`FindReplaceDlg.cpp:4445-4446`; test `not_found_beeps_unless_sounds_are_muted`). Notepad++ also
  flashes the window (`FlashWindowEx`); macOS has no window flash, so Tessera omits it (an
  exception).
- Count's digit grouping comes from the user's locale (`Locale.current`), because `std::locale("")`
  in a Finder-launched app reads no `LANG` and gives no grouping. It must give `1,234` under en-US and
  `1.234` under pt-BR, as on Windows.
- Menu commands and shortcuts: the keys of CMD-KEY-1 ([06-commands.md](06-commands.md)); Mark…
  has no default shortcut (Ctrl+M maps to ⌘M, which minimizes); Copy Marked Text has none, as in
  Notepad++.
- The Find pasteboard and Use Selection for Find (⌘E) follow MAC-FIND-1
  ([12-macos-integration.md](12-macos-integration.md)).
- Macro recording (`saveInMacro`) is M5. The extract's macro pause around the selection change
  asks the host, which answers "not recording" until then.

## Fixtures (M3a)

| Fixture | Rule | Checks |
|---|---|---|
| SRCH-EXT-01…12 | SRCH-EXT-1 | each escape; `\d999`; `\x4` literal; `\x41\` → `A\`+NUL; `ab\`; surrogate pair |
| SRCH-NUL-01…04 | SRCH-EXT-NUL | `\0`, `a\0`, `é\0` find what Notepad++ finds; replacement `x\0y` inserts `x` |
| SRCH-EMPTY-01…08 | flags table, SRCH-CRLF-1 | `^`, `$`, `\b`, `(?=x)` under Find Next, Replace All and Count, LF and CRLF files |
| SRCH-SMP-01…04 | regex semantics | `.` against U+1F600; `.{2}`; lookbehind over a surrogate pair |
| SRCH-NEXT-01…06 | SRCH-FIND-1 | wrap messages; up from position 0; Shift+Return; regex backward box; F3 before the dialog was opened does nothing; anchor at start, caret at end |
| SRCH-REPL-01…06 | SRCH-REPL-1 | first click only selects; replace + next with the continuation; stop-after-replace; wrap both ways; up finds the replacement, Extended replacement; `$1`, `\U…\E`, `(?1yes:no)`. Read-only: `find_window::tests::read_only_refused` and `replace_refuses_read_only` |
| SRCH-ALL-01…08 | SRCH-ALL-1 | ranges for down, up, wrap, in selection; one Undo reverts Replace All; selection after Replace All in selection; delta when the replacement is longer, shorter or empty |
| SRCH-MARK-01…05 | SRCH-ALL-1, SRCH-MARK-2 | indicator 31, bookmark lines, purge, clear in selection, copied text separators |
| SRCH-STAT-01…06 | SRCH-STAT-1 | each message and scope; 33-character query with `&`; reason rules; sticky empty-match flag; Count grouping under en-US and pt-BR |
| SRCH-HIST-01…03 | SRCH-HIST-1 | case-insensitive replace in the list; empty ignored; order |
| SRCH-OPT-01…04 | SRCH-OPT-1, SRCH-INSEL-1 | Regex disables whole word; history keeps `matchWord`; In selection auto-check at 1024 characters; rectangular selection disables it |
| SRCH-WORD-01…02 | flags table | whole word with Notepad++'s default word characters |

Unverified until the oracle runs: what Return does on the Mark tab; selected text containing line
breaks inserted into Find what; SRCH-EXT-NUL bytes for `a\0b` (an exception by design).

## Change History (SRCH-CHG-1)

Search › Change History (`NppCommands.cpp:1980-1988`). Scintilla marks every line changed since
the document was opened, whether saved since or not (`SC_MARKNUM_HISTORY_MODIFIED`, `_SAVED`,
`_REVERTED_TO_ORIGIN`, `_REVERTED_TO_MODIFIED`; the mask at `Notepad_plus.cpp:9381-9384`).

- **Go to Next Change** (`changedHistoryGoTo`, `Notepad_plus.cpp:9390-9423`): from the caret's
  line, the first changed line outside the caret's block of changed lines. If there is none, the
  first changed line up to and including the caret's.
- **Go to Previous Change** (`:9424-9440`): the last changed line before the caret's block. If
  there is none, the last changed line in the document.
- The caret goes to the start of that line (`SCI_GOTOLINE`). With no changed line, Notepad++ beeps
  (`:9447-9452`) and Tessera does nothing.
- **Clear Change History** (`clearChangesHistory`, `:9349-9376`) empties the undo buffer
  (`SCI_EMPTYUNDOBUFFER`, `:9369`), so nothing before it can be undone, and restarts the markers by
  turning change history off and on (`:9370-9371`), keeping the caret (`:9372`).
- The margin draws a modified line in "Change History modified" (orange, `FF8000`) and a line
  saved since in "Change History saved" (green, `00A000`) (stylers.model.xml:1994-1997; set up at
  `ScintillaEditView.cpp:3274-3343`). `config.xml`'s `isChangeHistoryEnabled` picks margin (1),
  indicator (2), both (3) or none (0).

Tessera: `npp_core::change_history` ports the line search. The markers come from the buffer's own
edits (`edits_since`) since its origin, the text when an editor first showed it or when Clear
Change History last ran. Every line an edit touches is changed, and a deletion marks the line it
left. A changed line is modified while an edit since the last save touches it, and saved
otherwise. The margin is Zed's gutter highlights in the two colours, drawn at 1 and 3, for the
rows on screen only, as Scintilla draws margins (`scintilla/src/MarginView.cxx:280-308`), again
after each scroll, edit and resize. The document's changed rows are kept per text, origin and
save, so a scroll or a resize walks no edit; an edit, a save or Clear walks them once (Zed's edit
iterators start from the first edit whatever range they are given). A document in large-file
mode draws no margin (audit 0.6.0 ticket 05). Clear
forgets every undo and redo transaction of the document (the same way Encoding › Convert to
empties undo), as `SCI_EMPTYUNDOBUFFER` does, and keeps the text and the caret. Deviations: an edit
undone back to the origin's text leaves no marker, where Scintilla keeps "reverted to origin" and
"reverted to modified" (blue and yellow-green); the colours are the model's, not the user's
`stylers.xml`; the indicator (2 and 3's underline) is not drawn. Reload from Disk keeps the
origin, so the reloaded difference shows as changes. Tests: `change_history_visits_changed_lines`,
`change_history_margin_marks_modified_and_saved_lines`, `clear_change_history_empties_undo`,
npp_core's `change_history` tests.
