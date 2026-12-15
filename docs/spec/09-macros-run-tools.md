# 09 — Macros, Run commands and hashing tools (M5)

Sources at tag `v8.9.9`, paths under `PowerEditor/src/`. Every rule is unverified until its fixture
exists ([14-conformance.md](14-conformance.md)). Storage is
[02-formats/shortcuts.md](02-formats/shortcuts.md) (SHORT-MACRO-1, SHORT-RUN-1, SHORT-TRUST-1);
command dispatch is [06-commands.md](06-commands.md). Child processes and the Keychain key are
[ADR 0019](../adr/0019-run-processes-and-keychain-key.md).

## Macro steps (MACRO-STEP-1)

A step is `recordedMacroStep` (`WinControls/shortcut/shortcut.h:283-303`): `message`, `wParam`,
`lParam`, `sParam`, and a type:

| Type | Meaning | Playback |
|---|---|---|
| 0 `mtUseLParameter` | Scintilla message with a numeric `lParam` | sent to the editor if macroable |
| 1 `mtUseSParameter` | Scintilla message with the text `sParam` | sent to the editor if macroable |
| 2 `mtMenuCommand` | a Notepad++ command, id in `wParam` | `WM_COMMAND` to the window (`shortcut.cpp:1062-1065`) |
| 3 `mtSavedSnR` | a saved Find/Replace action | `FindReplaceDlg::execSavedCommand` (`NppCommands.cpp:120-123`) |

- Macroable Scintilla messages are those of `recordedMacroStep::isMacroable`
  (`shortcut.cpp:925-1057`): the six text messages need type 1, the rest need type 0. Any other
  message, or the right message with the wrong type, is skipped at playback (1069-1070).
- After a text-changing message, playback sends `SCN_CHARADDED` with the first byte of `sParam`
  (`shortcut.cpp:1092-1106`). The Notepad++ notification handler skips its indentation and
  completion work during recording and playback (`NppNotification.cpp:202-221`).
- Scintilla reports 111 messages while recording (`scintilla/src/Editor.cxx:2997-3129`);
  `isMacroable` accepts 110. `SCI_LINEINDENT`, `SCI_LINEDEDENT`, `SCI_LINEREVERSE` and
  `SCI_CUTALLOWLINE` are recorded and skipped at playback; `SCI_SETCARETLINEBACKALPHA` and
  `SCI_SETVIRTUALSPACEOPTIONS` come only from files. Both lists are generated
  (`npp_core::macros::{MACRO_RECORDED, MACROABLE_TEXT, MACROABLE_NUMERIC}`).
- Tessera gives every macroable message a fidelity: exact, approx with the difference named, or
  none (`npp_core::macros::fidelity`; the table in `docs/specs/m5-commands/macros.md`). An approx
  message plays only once a fixture test pins Tessera's result beside Notepad++'s expected one,
  derived from the cited Scintilla lines, and names the difference.
- **Deviation: refusal.** A macro holding a step that Tessera cannot play is refused whole, by
  name, before any step runs, where Notepad++ skips only an unmacroable step. Such a step is a
  `none` message, a message not yet mapped, or a type-3 step. The reason: a partial replay can
  edit the wrong text, and a refusal leaves the document as it was. Unmacroable steps are still
  skipped, as Notepad++ does (`npp_core::macros::verdict`). The `none` messages, each because
  Zed's result would change other text than Notepad++'s:
  - `EDITTOGGLEOVERTYPE`: Zed has no overtype mode, so the typing after it would insert where
    Notepad++ overwrites. Tessera never records it.
  - Stuttered-page, display-line, paragraph and rectangle-extension (`…RECTEXTEND`) moves,
    with their `EXTEND`s: Scintilla needs the scroll position (:3142-3162), display sublines,
    folds (:3468-3482) or rectangle virtual space (`Notepad_plus.cpp:422`), which the pure text
    model cannot read. A different caret can make a following delete remove different text.
  - `DOCUMENTSTARTEXTEND`/`DOCUMENTENDEXTEND`: `MovePositionTo`/`SetSelection(caret)`
    (Editor.cxx:882-907,684-699) can retain overlapping stream selections, and rebuild a
    rectangle. Zed merges overlaps and lacks Scintilla's rectangle geometry.
- **Modelled messages.** Where Zed's nearest action would change other text than Scintilla,
  Tessera performs the message itself with a port of Scintilla's rules. It edits the buffer and
  sets the selections directly (`commands::edit::MODELLED`, `playback::Step::Model`), inside the
  macro's one undo step:
  - Horizontal scalar, word and subword moves, `HOME`, `LINEEND`, `VCHOME`, and their
    ordinary `EXTEND`s use `HorizontalMove`/`SelectionMove` (Editor.cxx:3708-3855).
    `CHARLEFT/RIGHT` collapse a nonempty selection to its edge; an empty caret moves one
    UTF-8 scalar. Word boundaries use Document.cxx:2150-2233; subwords use ASCII case/digit/
    punctuation runs and consecutive non-ASCII scalars (:2924-3022). `VCHOME` toggles only
    when the caret equals the first nonblank (:581-591), including an all-blank line.
    A normal horizontal move on a rectangle collapses to its low/high limit (:3814-3833).
    `SELECTALL` sets `(anchor,caret)=(length,0)` (:2449-2451); non-extended document
    moves drop additional ranges (:708-716,4007-4022). No following delete uses Zed's
    different grapheme, whitespace or selection-edge rules. Word classes remain the default
    UTF-8 classes until M1/M4 supply encoding/custom word characters, as for word deletes.
    Replacement-input recording counts scalars too, so selecting e + U+0301 records two
    `CHARLEFTEXTEND`s (`replacement_input_replays_the_same_text`).
    Before applying a model step, the adapter rejects a result that Zed would merge
    (overlaps or an empty caret touching another range, Z/selections_collection.rs:1398),
    preserving this step's input. Rectangle thinning that would need re-projecting the
    first row's caret x onto another row also fails before applying this step
    (S/Editor.cxx:608-617,581-605). These state-dependent errors abort the remaining
    playback and close its undo step; earlier completed steps remain undoable together.
    They are runtime errors, distinct from the whole-macro preflight refusals above.
  - `LINEUP/DOWN`, `PAGEUP/DOWN` and their `EXTEND`s run `npp_core::macros::model::vertical`,
    a port of `CursorUpOrDown`/`PositionUpOrDown` (Editor.cxx:3372-3466) and `PageMove`
    (:3142-3182). Approx: Scintilla's pixel x is the display column of Tessera's monospace
    font, tabs reaching their stop and East Asian wide characters taking two
    (`unicode-width`; Tessera had no width rule, and Zed lays text out by pixels). The x picks
    a position by `FindPositionFromX`'s midpoint rule (PositionCache.cxx:289-304).
    - lastXChosen is remembered across consecutive vertical moves, past the end of a shorter
      line. A message that calls `SetLastXChosen` resets it to the main caret's column even
      when it changes nothing: every modelled move and deletion, word deletes (:3923),
      `REPLACESEL` (:6485-6491), `NEWLINE` (:3365) and `PASTE` (:6361-6365). `CANCEL`,
      `LINEDELETE`, `COPY` and `SELECTALL` keep it (:4061-4069, 4147-4149, 6321-6323,
      6955-6957). Any other step, a
      type-2 command included, resets it only when it changes the text or the selections,
      which Tessera checks before the next vertical move; Notepad++'s commands were not read
      one by one for this. At a macro's first vertical move it is the main caret's column, not
      a goal left by moves the user made before playing
      (`a_message_that_changes_nothing_still_resets_the_column`).
    - Every caret moves; only the main one uses the remembered column (:3456). A rectangle
      drops to its main range and moves as a stream (:3452-3454); only `…RECTEXTEND` would
      extend it. LINEUP on the first line goes to 0 (:3398-3405) and LINEDOWN on the last to
      the document's end (EditView.cxx:735-737).
    - A page is the editor's whole visible rows less one, at least one (`LinesToScroll`,
      :317-329), read from Zed's editor at the step (Z/editor/src/element.rs:8649); it moves
      the main caret from its line, to line 0 or the document's end past either edge. Plain
      PAGE leaves one caret (`SetEmptySelection`, :709-716); EXTEND moves the main caret and
      keeps the other ranges as streams (`SetSelection`, :684-699). The scroll position is not
      modelled: Tessera does not scroll the view as Scintilla's `SetTopLine` would.
    - `HOMEWRAP`, `VCHOMEWRAP`, `LINEENDWRAP` and their `EXTEND`s, which Tessera's Home and End
      record, play as their plain forms: without wrap the display line is the document line
      (:3594-3632).
    - **Refused on a wrapped or folded view.** These messages need display lines equal to
      document lines. When the active editor has word wrap on or folded lines, or a page's rows
      are not known yet, the macro is refused by name before any step runs; a step that meets
      such a view later, after a View › Word Wrap or a tab switch, stops playback there
      (`a_wrapped_view_refuses_vertical_moves`, `folded_lines_refuse_vertical_moves`).
    - Tests: `npp_core::macros::model` (tab, wide characters, a shorter line, first and last
      lines, EXTEND, carets, rectangles, pages), `view_motion_fixtures_match_scintilla`,
      `down_down_end_replays_as_notepad`, `the_column_is_remembered_until_another_move`,
      `page_moves_by_the_view_s_rows`.
  - `CUT` and `COPY` run on the pure model. Notepad++'s Copy copies only when a range is
    nonempty (`win32/ScintillaWin.cxx:3022-3029`), taking every range in creation order, sorted
    for a rectangle, and ending each part with the document's EOL when there are several
    (`CopySelectionRange`, Editor.cxx:4493-4514). Each part is the document's bytes
    (`RangeText`, :4470-4473), so a line break inside it keeps its own bytes, though Zed's
    buffer holds LF: the model copies from the view Scintilla holds (`document_view`, as the
    selection hash does), and only the separator between parts is the EOL mode
    (`copy_keeps_crlf`, `copy_keeps_each_breaks_own_bytes`). Cut is that Copy, then `ClearSelection`
    (:2338-2344), and does nothing in a read-only document. So with an empty selection neither
    touches the text or the clipboard, where Zed's Cut and Copy take the whole line
    (Z/editor/src/clipboard.rs:376-383). The clipboard holds plain text, without Scintilla's
    rectangular marker, so a following Paste places it as Zed does
    (`cut_and_copy_match_scintilla`). `COPYALLOWLINE` stays Zed's Copy.
  - `CANCEL` keeps the main anchor/caret and drops additional stream ranges, preserving
    every rectangle row (Editor.cxx:4061-4069). Native Zed rectangles carry
    `SelectionGoal::HorizontalRange` (Z/editor/src/selections_collection.rs:419-457);
    Tessera's Begin/End Column Select sets the same marker. The adapter preserves it
    after model edits, without treating aligned ordinary carets as a rectangle.
    `model_cancel_then_clear_preserves_rectangle` pins "ab\ncd" with b/d selected:
    `CANCEL; CLEAR` leaves "a\nc" for a rectangle and "ab\nc" for stream ranges.
  - `TAB` and `BACKTAB` run `Editor::Indent` (Editor.cxx:4197-4278) in the pure
    model, with each document's `tab_size`/`hard_tabs` as `tabInChars`/`useTabs`.
    `tabIndents` is Scintilla's default true; `backspaceUnindents` is Notepad++'s
    default false (Parameters.h:740). Per-language/user overrides await config.xml (M4).
    Both flags are inputs to the pure model and tested in both states. Tab deletes a
    one-line selection before inserting to the next tab stop, or changing leading
    indentation. Backtab outside leading blanks moves only the caret. Multi-line
    ranges indent bottom-up and exclude an unselected final line (Document.cxx:1908-1920).
    Rectangles use each row as a stream range and retain the rectangle flag.
    Two known differences:
    - `backspaceUnindents` stays false, Notepad++'s default, until Notepad++'s settings are
      read: Notepad++ sets it from the language's or the user's tab settings
      (`ScintillaEditView.cpp:4442`, 4449), so with that option on, `DELETEBACK` in leading
      blanks deletes one character in Tessera where Notepad++ unindents.
    - A ragged rectangle loses its short rows in Zed: a nonempty row whose line ends before the
      rectangle's left edge gets no selection (Z/editor/src/selections_collection.rs:438),
      where Scintilla keeps an empty range at that line's end. `TAB` and `DELETEBACK` over such
      a rectangle therefore change fewer rows than in Notepad++.
  - `DELLINELEFT`, `DELLINERIGHT`, `LINEDELETE`, `CLEAR`, `DELETEBACK`,
    `DELETEBACKNOTLINE` run on `npp_core::macros::model` (UTF-8 byte offsets, LF,
    no virtual space). `DelWordOrLine` keeps the leftward anchor (:3871) and collapses
    rightward (:3874); `LineDelete` deletes only the main caret's line (:3226-3232).
    `Clear` and `DelCharBack` delete all active selections when any is nonempty
    (:2418-2453, 2497-2527; `ClearSelection`, :2268-2284). Sequential edits move every
    anchor/caret as `SelectionPosition::MoveForInsertDelete` does (Selection.cxx:37-73).
    The adapter applies each edit inside playback's existing batch/undo step; no Zed
    delete action or pre-deletion collapse runs. Tests include reverse selections,
    multi-carets, rectangles, and `DELLINELEFT; CLEAR` on `(3,1)` in "abcd" → "d",
    reverted by one Undo (`model_line_delete_then_clear_is_one_undo`).
  - `DELWORDLEFT`, `DELWORDRIGHT`, `DELWORDRIGHTEND` are `Editor::DelWordOrLine`
    (`scintilla/src/Editor.cxx:3858-3925`). Each selection in turn deletes from its caret to
    `NextWordStart` back, `NextWordStart` forward, or `NextWordEnd` forward
    (`Document.cxx:2150-2233`, `npp_core::char_class::next_word_*`), whatever it selects; a
    rightward delete first collapses the selection to its caret (`Editor.cxx:3870-3877`). Notepad++
    keeps additional selections for this (`SCI_SETADDITIONALSELECTIONTYPING`,
    `Notepad_plus.cpp:418`). Zed's own word deletion takes the selection and stops inside a run
    of spaces: from 13 in "foo bar.baz  q", Notepad++ leaves "foo bar.q" and Zed "foo bar.bazq".
    Approx in two ways:
    - The classes are Scintilla's UTF-8 ones (`npp_core::char_class`) in every document. In an
      ANSI document Scintilla makes every byte from 0x80 a word character. Tessera's buffers are
      UTF-8, so that rule waits on M1's encodings.
    - Notepad++'s word characters are Scintilla's defaults plus the user's custom list. Notepad++
      resets them after every lexer change (`ScintillaEditView.cpp:2372-2374`, 1646-1654). The
      custom list (`config.xml`) is not read yet.

    Tests `word_deletes_match_scintilla` and `word_delete_acts_at_every_caret`.
- **Type-2 steps play only when playback can tell they are done.** Notepad++ sends each command
  to its window procedure, which returns once the command is done, its dialogs answered
  (`shortcut.cpp:1062-1065`), so the next step sees the command's effect. Every recordable
  command is classified (`commands::macros::command_step`; pinned by
  `every_recordable_command_is_awaited_or_refused`):
  - Tessera's own commands return a task that resolves when the effect is done, prompts
    answered included (`commands::Done`): Reload waits for its question and the reload
    (`dirty_reload_then_text_keeps_the_text`), Set and Find for the match.
  - Save, Close, New and Save All run through calls that return their tasks. The menu's Save
    All (`menus::save_all`) detaches its own, so the steps after it would save later edits
    (`save_all_then_text_saves_only_what_came_before`). Clone to Other View is Tessera's own
    command and returns the clone's task (`clone_then_next_tab_then_text_stays_in_the_clone`).
  - The other Zed actions are immediate: their handlers finish before they return
    (`commands::macros::IMMEDIATE`).
  - Refused, and named in the refusal: Close All and the other `IDM_FILE_CLOSEALL*` commands,
    which close documents in a task Zed does not return; and the 16 recordable commands Tessera
    does not perform yet. Find Next, Find Previous and Find (Volatile) Next and Previous are
    Tessera's own (M3's Find window, done when they return). Awaiting Close All was considered and not taken: Zed's close
    of many items runs in its pane's detached task, and refusing it keeps the steps after it
    from editing a document that is closing (`open_and_close_all_refuse_the_macro`).
- Type-3 steps are kept and written back; until the Find dialog's saved commands exist (M3), a
  macro with one is refused by name.

## Recording (MACRO-REC-1)

- Start, Stop and Toggle recording (`IDM_MACRO_STARTRECORDINGMACRO`,
  `IDM_MACRO_STOPRECORDINGMACRO`, `IDC_EDIT_TOGGLEMACRORECORDING`, `NppCommands.cpp:1444-1474`):
  start clears the current macro and starts Scintilla recording in both views; stop ends it.
- Steps come from Scintilla's `SCN_MACRORECORD` (`NppNotification.cpp:527-565`), which first turns a
  one-character `SCI_REPLACESEL` of `\n` or `\r` into `SCI_NEWLINE`; in a Windows-EOL document the
  `\n` of a CR LF pair replaces the `SCI_NEWLINE` its `\r` made, so one Enter is one step. They
  also come from recordable commands (CMD-REC-1); Insert Date Time first removes the
  `SCI_REPLACESEL` and `SCI_ADDTEXT` its insertion recorded (`NppCommands.cpp:4626-4641`).
  Tests `newline_steps_normalize_as_notepad`, `datetime_drops_its_text_steps`.
- How the Find dialog records its type-3 steps has not been read yet (`FindReplaceDlg.cpp`; M3).
- Tessera records from the editors of the panes only (plan, Decisions › Editor steps); text typed in
  any other field never becomes a step. Test `search_bar_typing_not_recorded`.
- Tessera's three sources (`crates/tessera/src/commands/macros.rs`):
  - the funnel, for menu commands and every Notepad++ key (type 2). A Zed-performed command acts
    on the focused field, so it is recorded only when that is the pane editor (test
    `search_bar_commands_not_recorded`);
  - the keystroke observer, for the base layer's editor keys. Each records the Scintilla message
    that does the same thing; Zed's Home becomes `SCI_VCHOMEWRAP`, and Enter records its line ending
    one character at a time, so the EOL rule makes it one `SCI_NEWLINE`;
  - the pane editors' `InputHandled`, for typed text. Text still being composed is not recorded,
    only the committed text, as Scintilla drops tentative input (`S/Editor.cxx:2179-2182`; test
    `marked_text_is_not_recorded`). An input that replaces text near the caret (press and hold,
    an accessibility completion) carries a range relative to the caret
    (`editor/src/input.rs:2885-2920`). It records the macroable steps that select that range,
    `CHARLEFT` or `CHARRIGHT` to its end and `CHARLEFTEXTEND` over it, before its
    `REPLACESEL`. The counts are Scintilla's scalar steps, so Tessera replays its own
    recording onto the same text. A commit's range is the composition, which was never recorded, so a commit
    records its text alone (test `replacement_input_replays_the_same_text`). With several
    carets Zed replaces the same relative range at each (`editor/src/input.rs:43-66`), taken
    from the carets before the edit, which the recorder keeps from `SelectionsChanged`. The
    moves select it at every caret at once (`replacement_input_at_two_carets_replays`). When the
    range holds a different number of steps at two carets, no one sequence selects both, and
    playback refuses the recording, saying why (`uneven_replacement_refuses_the_recording`).
- Cut, Copy, Paste and Move Line Up/Down record the Scintilla messages Notepad++ sends for them,
  with the editor focused (`npp_core::macros::command_messages`; `NppCommands.cpp:495-660,
  2149-2155`). Test `recording_matches_fixture`.
- **Deviation: a recordable command records itself alone.** While a command runs, Scintilla also
  records the messages Notepad++ sends it: Delete records `SCI_CLEAR` before `IDM_EDIT_DELETE`. Tessera
  sends no Scintilla messages, so it records the command alone. This is a reading of the sources,
  not measured on Windows.
- **Not recorded:**
  - Transpose, the kill ring and the character palette, which have no Scintilla message;
  - Copy Link, Cut/Copy/Paste Binary and Paste as HTML/RTF, whose `SCI_REPLACESEL` text Tessera
    does not reproduce;
- A command chosen from the editor's context menu records like the menu bar's: that menu is
  built from `contextMenu.xml` and carries the funnel's `NppCommand` (EDIT-CTX-1), as Notepad++
  records its context menu through `WM_COMMAND`. Test `a_context_menu_command_is_recorded`.
- Start Recording is greyed while recording, and Stop Recording while not (`Notepad_plus.cpp:2838-2846`).
  Test `start_and_stop_recording_grey_each_other_out`.

## Playback (MACRO-PLAY-1)

`Notepad_plus::macroPlayback` (`NppCommands.cpp:83-153`):

1. Before each step, if the active document changed since the previous step and has not been seen
   in this playback, an undo group opens on it (100-115).
2. Steps run in order; a step that switches documents (a type-2 New, Next Tab, Close) makes the
   following steps act on the new active document.
3. At the end each document still open closes its undo group, so one Undo per document reverts the
   whole macro (126-149). A document the macro closed is skipped.

Playback (`IDM_MACRO_PLAYBACKRECORDEDMACRO`, 1476-1481) and Run a Macro Multiple Times
(1483-1498) do nothing while recording. Tessera plays a step synchronously on the active editor
(plan, Decisions › Playback). Test `playback_is_one_undo_per_document`.

- Playback is greyed while recording or with no macro (`Notepad_plus.cpp:2842`). Test
  `playback_does_nothing_while_recording`.
- Tessera maps the rows below (`commands/macros.rs`, `editor_action`) and refuses any other by
  name (test `unmapped_step_refuses_macro`):
  - exact, each checked against Scintilla (`exact_rows_match_scintilla`): `NEWLINE`, `DELETEBACK`,
    `CLEAR`, `CUT`, `COPY`, `COPYALLOWLINE`, `PASTE`, `LINEDELETE`,
    `MOVESELECTEDLINESUP/DOWN`, `HOME`, `LINEEND`, `DOCUMENTSTART`, `DOCUMENTEND`;
  - type-2 commands. A Zed-performed one runs its action at once, before the next step, as
    Notepad++'s `SendMessage` does (`shortcut.cpp:1062-1065`; test
    `a_command_step_runs_before_the_next`); the funnel would dispatch it later. The others go
    through the funnel, and Save and Close are awaited. New is awaited too: Zed adds its editor
    asynchronously (`editor/src/editor.rs:3017-3035`), so text after it would land in the old
    document (test `new_then_text_goes_to_the_new_document`). Tab switches activate at once (test
    `next_tab_then_text_goes_to_the_next_document`). The
    Close All family closes in a detached task playback cannot await, so a macro holding one is
    refused (`open_and_close_all_refuse_the_macro`).
  - approx, with a fixture beside Notepad++'s expected result:
    - `SCI_REPLACESEL` plays as typed input, as Notepad++ follows a text step with `SCN_CHARADDED`
      (`shortcut.cpp:1092-1106`). Zed's bracket wrapping is off (EDIT-PAIR-1), so "(" over "x"
      gives "(" as in Scintilla. Auto-insert and advanced indentation wait while a macro plays
      (`typed_text_matches_replacesel`, `auto_insert_follows_config_xml`).
- **Tessera refuses some of its own recordings.** A recording holding a `none` message
  is refused whole. Tab, Backtab, the arrow and page keys and the wrap forms of Home and End
  now play through the pure model, so every editor key Tessera records plays on an unwrapped,
  unfolded view; `unplayable_recorded_messages_are_listed` pins that the list is empty. Recorded commands are refused as MACRO-STEP-1 lists.
- A refused macro shows a prompt that names the step and the reason; no step runs.
- **Undo and Redo in a macro.** Notepad++ records them as type-2 steps (`NppCommands.cpp:4432-4433`)
  and plays them inside the macro's undo group. There, Scintilla's Undo reverts what the group
  holds so far, the macro's own edits in that document (`scintilla/src/Document.cxx:1605-1616`,
  `UndoHistory.cxx:565-579`). Tessera closes the document's transaction before the step and opens
  a new one after it. The step then reverts the same edits; Zed's Undo also requires no open
  transaction (`text/src/text.rs:399`). One Undo after the macro reverts what the macro did after
  its last Undo or Redo, as in Notepad++. Test `recorded_undo_replays`.
- **One transaction per document, not per view.** Views of one document share its buffer
  (`editor/src/editor.rs:1904`), and Zed counts open transactions per buffer
  (`text/src/text.rs:244`). Playback opens one per buffer, through the view that first touches it,
  and Undo closes that one. A guard closes every open transaction when playback ends, by an error
  or an unwind too (`clones_share_one_undo_step`, `an_error_mid_macro_closes_the_undo_step`,
  `a_dropped_playback_closes_the_undo_step`). A
  pane or tab step ends its batch: focus, and with it the active pane, moves only when the
  update's effects flush.
- A recording played back on its starting text gives the recorded result
  (`playback_replays_the_recording`).

## Run a Macro Multiple Times (MACRO-MULTI-1)

`WM_MACRODLGRUNMACRO` (`NppBigSwitch.cpp:1683-1800`): trust is checked first (SHORT-TRUST-1). With a
count, the macro runs that many times inside one set of undo groups. "Run until the end of file"
(1769-1799) keeps `currLine`, `lastLine` (last line index) and the deltas of the previous run, and
after each run, in this order:

1. From the third run, it stops if the direction the previous deltas record differs from the one
   before it (`cursorMovedUp != (deltaCurrLine < 0)`) and the previous `deltaLastLine >= 0`;
   these are the deltas computed after the run before, not yet refreshed.
2. It saves `cursorMovedUp = deltaCurrLine < 0`, then refreshes `deltaLastLine` (line count − 1 −
   `lastLine`) and `deltaCurrLine` (caret line − `currLine`).
3. It stops if `deltaCurrLine == 0` and `deltaLastLine >= 0`.
4. It adds `deltaLastLine` to `lastLine` only when `deltaLastLine < deltaCurrLine`.
5. It adds `deltaCurrLine` to `currLine`, then stops if `currLine > lastLine`, `currLine < 0`, or
   `deltaCurrLine == 0 && currLine == 0 && (deltaLastLine >= 0 || cursorMovedUp)`.

Test `run_to_eof_stops_as_notepad`.

The dialog (`RunMacroDlg`, `WinControls/shortcut/RunMacroDlg.cpp`) lists "Current recorded
macro" first when a macro is recorded and recording has stopped, then the saved macros
(`initMacroList`, 24-41); the count holds at most four digits, starts at 1 and reads below 1 as 1
(52-55, 168-182); OK does nothing with an empty list (150-156). The command does nothing while
recording (`NppCommands.cpp:1483-1498`) and is greyed unless a macro is recorded and not being
recorded or a saved macro exists (`Notepad_plus.cpp:2845`).

**Undo.** Notepad++ collects the documents a run touches in one list (`docs4EndUA`) that every
`macroPlayback` call shares, and ends their undo actions once, after the last run
(`NppBigSwitch.cpp:1755-1818`, `NppCommands.cpp:83-153`): one Undo reverts every run. Tessera does
the same (`playback::play_runs`). The Wave C1 brief asked for "one undo group per run, as
Notepad++ does"; the source shows one group for all runs, and the source wins.

Tessera: Run closes the dialog, where Notepad++'s stays open; the dialog is a workspace modal
(`commands::macros::RunMacroDialog`). The caret line and line count come from the active editor's
text. Test `run_multiple_times_is_one_undo_and_stops_at_eof`.

## Saving a macro (MACRO-SAVE-1)

Save Current Recorded Macro (`IDM_MACRO_SAVECURRENTMACRO`, `NppCommands.cpp:1500-1509`;
`Notepad_plus::addCurrentMacro`, `Notepad_plus.cpp:5952-5991`) asks for a name and a key, appends
the macro to the Macro menu with id `ID_MACRO + n`, rebuilds the accelerators and marks
`shortcuts.xml` for writing (SHORT-WRITE-1). It is greyed with no macro, while recording, and once
the current recording is saved (`_recordingSaved`, `Notepad_plus.cpp:2843-2844`), until the next
recording starts. Test `saved_macro_round_trips`.

Tessera writes `shortcuts.xml` at once through the settings door (`user_shortcuts::change`), with
the steps in `<Action>` form (`npp_core::macros::to_file`), stores its HMAC (SHORT-TRUST-1) and
rebinds the keys. The Shortcut dialog checks the key as the Shortcut Mapper does (CMD-MAP-1). A
saved macro is listed after the Macro menu's own items, between separators, consecutive macros of
one `FolderName` in a submenu, then "Modify Shortcut/Delete Macro..."
(`IDM_SETTING_SHORTCUT_MAPPER_MACRO`; `Notepad_plus.cpp:551-570`, `DynamicMenu::createMenu`,
`Parameters.cpp:976-1040`). Choosing one checks trust, then plays it as Playback does, one run
(`NppCommands.cpp:4330-4386`); Notepad++ does not check for recording there, and neither does
Tessera. Tests `save_current_recorded_macro_lists_and_plays_it`,
`saved_macros_and_commands_are_listed_and_greyed`.

## Run commands (RUN-EXEC-1)

`Command::run` (`WinControls/StaticDialog/RunDlg/RunDlg.cpp:207-260`):

1. **Split** (`extractArgs`, 46-94): the program is everything up to the first space outside double
   quotes (quotes kept); the arguments are the rest, with leading spaces and trailing spaces
   removed. A command line longer than `MAX_PATH` (260) characters gets `cmdEntierLen = 259`
   (53-56), and the scan and the copy use it differently: the program is scanned only over indexes
   0–258 (`i < cmdEntierLen`; no space there makes the whole 259 the program and leaves no
   arguments), but the argument copy runs through index 259 (`i <= len2`, 74-79), the line's 260th
   character, into a 260-character buffer (`args[MAX_PATH]`, 212-219). So `x` + space + 259 × `a`
   runs `x` with 258 `a`s. A line of 260 or fewer is not cut.
   Lengths count UTF-16 units and stop at a NUL (`wcslen`). Only a space splits, not a tab; a
   leading space gives an empty program; an unbalanced quote takes the rest into the program; a
   program followed only by spaces gets no arguments (Notepad++ then reads `args[-1]`, 82). A cut
   through a surrogate pair drops its first half (Tessera; Rust text cannot hold it). Test
   `extract_args_cut_scans_259_and_copies_260` (`npp_core::run`).
2. **Environment** (`ExpandEnvironmentStrings`, 220-230): `%NAME%` is replaced by Windows
   environment values, into a 260-unit buffer for the program and 520 for the arguments; a name
   that is not defined stays as written, and the name is looked up ignoring case (Microsoft,
   `ExpandEnvironmentStringsW` reference, learn.microsoft.com, read 2026-11-16). `%%` and an
   unclosed `%` stay as written too; how Windows treats `%A%B%` with `A` undefined is not
   documented, fixture RUN-F-VARS. It runs before step 3, so an environment value holding
   `$(FILE_NAME)` is expanded. Tessera's lookup is case-sensitive, as the macOS environment is
   (deviation). Test `env_expands_from_the_mac_environment`.
3. **Variables** (`expandNppEnvironmentStrs`, 124-200): `$(NAME)` for the eleven names of
   `RunDlg.h:27-37` is replaced, matched case-sensitively (`whichVar`, 96-122). An unknown name,
   `$()` or a `$(` without `)` copies only the `$` and the scan resumes at `(` (146, 184), so
   `$(X$(FILE_NAME))` expands the inner name. A value is never scanned again, and comes through a
   `CURRENTWORD_MAXLENGTH` (2048, `RunDlg.h:25`) buffer, so at most 2047 units. The result holds at
   most `strDestLen - 1` units: 259 for the program, 2567 for the arguments (212-217). Tests
   `variables_expand_as_rundlg`, `expansion_stops_at_the_buffer`.

   | Variable | Value |
   |---|---|
   | `FULL_CURRENT_PATH`, `CURRENT_DIRECTORY`, `FILE_NAME`, `NAME_PART`, `EXT_PART` | the active document's path, its folder (`PathRemoveFileSpec`; empty for an untitled `new 1`, `/` at the root), its last component, that name without its extension, and the extension from the last dot of the name, dot included, so `.gitignore` is all extension, and none when the text after that dot holds a space, since "a valid file name extension cannot contain a space" (`PathFindExtensionW` reference, learn.microsoft.com, read 2026-11-16) (`NppBigSwitch.cpp:1071-1105`). Test `path_parts_as_shlwapi`. Each value ends at a NUL, as the `wchar_t` copies do |
   | `CURRENT_WORD` | the selection, or the word at the caret when nothing is selected, which also selects that word (`getSelectedTextToWChar(expand = true)`, `ScintillaEditView.cpp:2861-2873`); cut at 2047 units (`wcsncpy_s … _TRUNCATE`, `NppBigSwitch.cpp:1120-1124`) |
   | `CURRENT_LINE`, `CURRENT_COLUMN` | the caret's line and column, both from 0, as decimal (`SCI_LINEFROMPOSITION`, `SCI_GETCOLUMN`; `ScintillaEditView.h:505-507`, 545-547; `RunDlg.cpp:165-170`). The column moves a tab to the next tab stop and counts any other character as one (`scintilla/src/Document.cxx:1831-1857`, `NextTab` 1315). Test `line_column_and_word_as_editview` |
   | `CURRENT_LINESTR` | the caret's line with its line ending; empty when the line is 2048 bytes or more (`getLine`, `ScintillaEditView.cpp:2991-3008`; `NppBigSwitch.cpp:1125-1128`) |
   | `NPP_DIRECTORY`, `NPP_FULL_FILE_PATH` | Notepad++'s own folder and executable (`GetModuleFileName`, `NppBigSwitch.cpp:1211-1232`) |

   Notepad++'s path values cannot pass `MAX_PATH`; Tessera passes a macOS path whole.

   macOS mapping (`npp_core::run`, `commands/run.rs`): the path values are the document's POSIX
   path and its parts, `/` separated (an untitled tab's name is its path, its folder empty);
   `CURRENT_WORD`, `CURRENT_LINE`, `CURRENT_COLUMN` and `CURRENT_LINESTR` are read from Zed's
   editor with Scintilla's rules above; `NPP_DIRECTORY` is the folder holding `Tessera.app` and
   `NPP_FULL_FILE_PATH` is `Tessera.app` itself, the bundle standing for the executable.

4. **Launch**: `ShellExecute(hWnd, "open", program, arguments, cwd, SW_SHOW)` (238): a URL opens
   in the browser, a document in its application, a program runs. A return value ≤ 32 shows an
   error with the command and arguments (244-257).

Tessera (ADR 0019):

- Steps 1 and 3 as above. Step 2 expands `%NAME%` from Tessera's environment, so a Windows command
  that uses `%USERPROFILE%` fails visibly rather than silently.
- The program's double quotes are the line's grouping syntax, which `ShellExecute` takes off the
  file it opens; Tessera removes them right after the split, before steps 2 and 3, so a quote a
  value brings stays in the name (`/tmp/a"b` runs as itself; test
  `value_quotes_stay_in_the_program`). Deviation: the 259-unit cut then counts the program
  without its quotes. The expanded program is classified in this order
  (`npp_core::run::launch`, test `launch_opens_urls_and_paths_and_refuses_windows_programs`): a
  URL (`scheme:` with a scheme of two or more letters, digits, `+`, `-`, `.`, starting with a
  letter, so `C:\x.exe` is not one) is opened; a Windows-only program (below) is refused; a
  program with no `/` always runs, looked up on `PATH`; a path with a `/` that is an existing
  document, a folder (an app bundle among them) or a file without execute permission, looked
  for from the child's working folder, is resolved by the file system (its links and `..`, never
  by text, so `link/../x` is the `x` beside the link's target) and is opened once the file-link
  check (`links::checked_file_target`, CFG-DEV-8) accepts it, and is refused with the reason in the
  Run error message otherwise; anything else runs, an existing program included. Opening uses
  `NSWorkspace` (`open`), never runs, and passes no arguments. Deviation: `ShellExecute`
  (`RunDlg.cpp:238`) looks a bare name up in the current folder before `PATH`; Tessera never
  takes a bare name from the document's folder, so a document there named like a program
  (`git`, `wc`) is neither opened nor run in the program's place (security audit run 2,
  `bare-program-classified-against-document-folder`). Tests `url_opens_not_executes`,
  `system_documents_are_not_programs`.
  URLs go directly to the URL API without a filesystem lookup.
- Anything else runs with no shell, as `ShellExecute` does (238): the program and arguments are
  expanded as text in Notepad++'s order (steps 1-3), the program, its syntax quotes removed, is started
  directly (`std::process::Command`, a bare name looked up in `PATH`), and the arguments become
  its argv as a Windows program's C runtime would split them (`npp_core::run::split_args`, from
  Microsoft's "Parsing C command-line arguments", learn.microsoft.com, read 2026-11-16): spaces
  and tabs separate, double quotes group and are removed, `""` inside quotes is a quote,
  backslashes are literal except before a quote. A value can move argument boundaries, as in
  Notepad++ (a file name with a space becomes two arguments unless the line quotes it, and a
  value's own quotes close and reopen the line's), but nothing in it is ever executed: `$(( ))`,
  backticks, `$()`, `;` and newlines reach the program as text. Tests
  `arguments_split_as_the_msvc_runtime` (`npp_core::run`),
  `values_reach_the_program_as_literal_argv` and `quoted_program_path_runs_with_its_arguments`,
  which start a dumper script written to a temporary folder and read back its argv and working
  folder; `variables_expand_as_rundlg` checks the values. This replaces a `/bin/zsh -f -c` design
  whose environment-variable transport an arithmetic subscript defeated (Codex review m5d, P1).
- `NPP_DIRECTORY` and `NPP_FULL_FILE_PATH` are the app bundle's folder and `Tessera.app`. Open
  question (ticket 9): the shipped "Open selected file path in new instance" command
  (`NppConstants.h:447-449`) is an existing path with arguments; `Tessera.app` is an
  application, which the file-link check refuses, so the command reports that it was not opened
  (test `url_opens_not_executes`). Passing the arguments needs New Instance's rules, which are
  M2's.
- The app half is `crates/tessera/src/commands/run.rs`: `run_line` reads the variables from the
  active editor (the document's line ending kept, an untitled tab's name as its path; tests
  `values_reach_the_program_as_literal_argv`, `untitled_tab_runs_at_home`) and goes
  through a `Host`, so tests record opens and launches. The child is the program and its argv,
  with the login shell's `PATH`, the document's folder (else home) as working folder, stdin from
  `/dev/null`, and stdout and stderr drained on separate threads so the child can keep writing.
  Tessera logs each stream's byte count and the exit status. Tessera reaps the child on a thread.
  The login shell's `PATH` is read again for each command (up to `LOGIN_SHELL_LIMIT`, 10 s). The
  tests start processes through `System`'s process builder (`command`). Deviation: an empty
  selection reads the word at the caret but does not select it, as
  `expandWordSelection` does. The Run dialog and the saved commands of `shortcuts.xml` (RUN-DLG-1)
  are its callers.
- `cmd`, `cmd.exe`, `powershell` and `.exe`/`.bat` programs are reported as Windows-only and not run
  ([windows-mapping.md](windows-mapping.md)). Open Containing Folder › cmd and PowerShell open
  Terminal at the folder instead (`NppCommands.cpp:241-272` run `%COMSPEC%` or PowerShell with
  `$(CURRENT_DIRECTORY)` as the working folder), or the home folder for an untitled tab, with
  `/usr/bin/open -a Terminal <folder>`, the folder one argv element. Tests
  `terminal_opens_at_the_document_folder`, `hostile_folder_reaches_terminal_as_one_argument`
  (asserts the argv; Terminal is not launched).
- View › View Current File in Firefox, Chrome and Edge (`NppCommands.cpp:2499-2560`): Notepad++
  looks up `firefox.exe`, `chrome.exe` or `msedge.exe` under the registry's App Paths and
  `ShellExecute`s it with the quoted path; an untitled tab opens nothing (2506), and a missing
  browser shows "Application cannot be found in your system." (2550-2556). Tessera asks Launch
  Services for `org.mozilla.firefox`, `com.google.Chrome` or `com.microsoft.edgemac` and runs
  `/usr/bin/open -a <app> <file>`, the file one argv element, only on that command. The menu
  greys out a browser Launch Services cannot find; the command, reached by a shortcut, shows
  Notepad++'s message. Notepad++'s legacy Edge fallback (2540-2548) and Internet Explorer have no
  macOS counterpart. Tests `view_in_browser_opens_the_saved_file_only`,
  `hostile_file_reaches_the_browser_as_one_argument` (asserts the argv; no browser is launched),
  `a_missing_browser_is_greyed_out`.
- Trust is checked first for saved commands (SHORT-TRUST-1). A command typed in the Run dialog is
  not checked: OK reads the box into a `MAX_PATH` buffer, so at most 259 units, and runs it
  (`RunDlg.cpp:394-411`).

## The Run dialog (RUN-DLG-1)

Run › Run... (`IDM_EXECUTE`, `NppCommands.cpp:2948-2956`; `RunDlg::run_dlgProc`,
`RunDlg.cpp:314-500`): a box for the program and its arguments, "..." to pick a file (a path with
a space is quoted, 459-476), a menu of the variables that appends `$(NAME)` to the box
(`insertVariable`, 264-311), Run, Save... and Cancel.

- **Run** (`IDOK`, 394-411) reads the box as `GetDlgItemText` into `wchar_t[MAX_PATH]` reads it,
  at most 259 UTF-16 units, runs it as RUN-EXEC-1 does, and closes the dialog. Nothing else runs
  anything: not opening the dialog, typing, a variable, "...", Save... or Cancel, and nothing runs
  at launch (ADR 0011).
- **Save...** (413-457) opens the Shortcut dialog for a name and a key, appends a `UserCommand`
  to `shortcuts.xml`'s Run commands with id `ID_USER_CMD + n`, and adds it to the Run menu. Tessera
  writes the file at once through the settings door and rebinds the keys.
- The saved commands follow the Run menu's own items between separators, folder runs in a
  submenu, then "Modify Shortcut/Delete Command..." (`IDM_SETTING_SHORTCUT_MAPPER_RUN`;
  `Notepad_plus.cpp:551-570`). Choosing one checks trust first (`NppCommands.cpp:4330-4375`), then
  runs it (4387-4396).

Tessera: the variables are buttons under the box rather than a pop-up menu; the combo box's
list drops down from a button beside the box (RUN-HIST-1); a Windows-only program shows its report in the dialog and
the dialog stays (RUN-EXEC-1). Test `run_dialog_runs_only_on_run_and_saves_commands`, which
records launches through a `Host` and checks that typing and Save... start nothing, Run and the
saved command each start the program once, and a file edited outside Tessera blocks the saved
command with Notepad++'s warning.

## Run dialog history (RUN-HIST-1)

`RunDlg` keeps its earlier commands only in its combo box, in memory, for the life of the process;
nothing is written to `config.xml` or `shortcuts.xml`. A run that starts (`ShellExecute` result
above 32) adds the command (`addTextToCombo`, `RunDlg.cpp:394-406`); one that fails removes it
(`removeTextFromCombo`, `:407-409`); the browse button adds the picked file, quoted when it holds
a space (`:459-478`). The combo is `CBS_SORT` (`RunDlg.rc:34`) and `CB_FINDSTRINGEXACT` ignores
case (`:506-522`), so the list is sorted without case and holds one spelling of each command.
The dialog is created once and only hidden (`doDialog`, `:524-530`), so the list and the box's
text outlive a close: Tessera keeps both in memory (`RunMemory`) and a new Run dialog opens with
them; choosing an entry from the list puts it in the box. Model: `npp_core::run::History`, test
`run_history_is_a_sorted_combo`; dialog `crates/tessera/src/commands/run.rs`, test
`run_history_lists_earlier_commands`.

## Hashing tools (HASH-1)

Tools › MD5, SHA-1, SHA-256, SHA-512 (`NppCommands.cpp:3580-3730`, dialogs in
`MISC/md5/md5Dlgs.cpp`):

- **Generate…** (text): the digest of the text typed in the dialog, as UTF-8 bytes, lowercase hex
  (`HashFromTextDlg::generateHash`, `md5Dlgs.cpp:359-420`); with "each line" on, one digest and
  CR LF per line, split on LF with a trailing CR dropped, and an empty line (or a CR-only one)
  gives a bare CR LF, not the digest of nothing (`generateHashPerLine`, 422-510, empties at
  436-451). Test `per_line_hash_leaves_empty_lines_blank`. Without "each line" the text stops at
  its first NUL (`strlen`, 377-400) and each break counts as CR LF, the line end of the Windows
  multi-line edit control the text comes from; empty text gives an empty result (416-419). The
  result follows every change to the text (579-592) (test `text_digest_hashes_crlf_text_up_to_a_nul`).
- **Generate from files…**: one line per chosen file, `<hex>  <file name>` ending in CR LF, over the file's bytes; the chosen paths are listed beside it
  (`md5Dlgs.cpp:128-190`). Tessera streams the file rather than loading it whole. Test
  `file_hash_streams`. An unreadable file is skipped for MD5 (`digestFile` returns null, 138-151)
  but ends a SHA run with nothing shown (`return FALSE`, 156-158); a run that lists nothing keeps
  the lists as they were (203-206) (test `files_listing_follows_hash_from_files_dlg`). Files are
  chosen in macOS's open panel, several at once, and hashed off the main thread.
- **The dialogs** (HASH-2, `md5Dlgs.rc`, CMD-DIALOG-1; `crates/tessera/src/commands/hash.rs`):
  "Generate <digest> digest" with "Treat each line as a separate string", the text box, the result
  box, Copy to Clipboard and Close; "Generate <digest> digest from files" with "Choose files to
  generate <digest>...", the path list, the result list, Copy to Clipboard and Close. Copy to
  Clipboard copies the result only when there is one (211-228, 617-633). Notepad++ titles
  SHA-512's files dialog "SHA-1" (`md5Dlgs.cpp:316-320`); Tessera says SHA-512. Tests
  `generate_hashes_the_typed_text`, `generate_from_files_lists_paths_and_digests`.
- **Generate from selection into clipboard**: only with a single selection, not empty; the digest
  is of the selection's document bytes up to its first NUL (`strlen` on `SCI_GETSELTEXT`,
  `NppCommands.cpp:3598-3620` for MD5, 3677-3730 for SHA). Test
  `selection_hash_uses_document_bytes_and_stops_at_nul`. The bytes are Scintilla's: UTF-8 for a
  Unicode document (Notepad++ edits UTF-16 files as UTF-8) and for a named code page, chosen or
  detected by uchardet as it is by default (`Buffer.cpp:2262-2266`, `Parameters.h:763`), which
  Notepad++ converts to UTF-8 on load (`Buffer.cpp:2284-2295`), so "é" under Windows-1252 hashes
  C3 A9 (`commands/tools.rs`; tests `selection_digest_goes_to_the_clipboard`,
  `a_code_page_hashes_as_utf8`). Each break is hashed as the bytes it really has, CR LF, LF or a
  lone CR, from M1's registry (`commands::document_view`), not Zed's LF (tests
  `selection_hash_uses_document_bytes_and_stops_at_nul`,
  `selection_digest_keeps_the_documents_line_endings`). One known difference remains: a raw ANSI
  file with encoding detection off (`Buffer.cpp:2262-2266`, `2306-2312`) is held as its own bytes
  by Notepad++ and hashed so, "é" as E9; M1 always names a code page for a file that is not UTF-8
  (ENC-SYS-1), so Tessera hashes its UTF-8 (C3 A9).
- Digests use the locked `md-5`, `sha1`, `sha2` crates (plan, Decisions › Libraries), checked
  against the published vectors (`digests_match_vectors`).
