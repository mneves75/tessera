# M5 ticket 8: macro recording and playback (plan, for review)

Written 2026-11-16 from source reading only; nothing built. Scope: Start, Stop and Toggle
recording, and Playback of the current macro. Saving, the Macro menu's saved macros and Run a Macro
Multiple Times wait on `xml.rs` (M4). Roots as in [plan.md](plan.md): **N** = Notepad++ v8.9.9
`PowerEditor/src/`, **S** = its `scintilla/src/`, **Z** = Zed v1.28.1 crates. The command path,
playback core (`crates/tessera/src/playback.rs`) and undo rule are plan.md's Decisions; this file
does not restate them. Normative rules stay in `docs/spec/09-macros-run-tools.md` (MACRO-*).

## What Notepad++ records

Three streams feed `_macro`, in the order they happen:

1. **Scintilla messages.** While recording, `Editor::WndProc` reports every message to
   `NotifyMacroRecord` (`S/Editor.cxx:6286-6288`), which passes on only the 111 messages of its
   switch (2997-3129; `SCI_NEWLINE` falls through to `default`) as `SCN_MACRORECORD`. Typed text arrives as `SCI_REPLACESEL` with the text,
   except IME composition (`CharacterSource::TentativeInput`, 2179-2182); each EOL character of a
   typed newline arrives as its own `SCI_REPLACESEL` (3354-3361). Notepad++ turns a one-character
   `\n` or `\r` `SCI_REPLACESEL` into `SCI_NEWLINE`, dropping the second of a CR LF pair
   (`N/NppNotification.cpp:527-565`).
2. **Menu commands.** `WM_COMMAND` appends a type-2 step after performing one of 194 ids
   (`N/NppCommands.cpp:4418-4644`; CMD-REC-1, `npp_core::shortcuts::RECORDABLE_COMMANDS`). Cut,
   Copy, Paste and Move Line Up/Down are left to their Scintilla messages (4615-4621); Insert Date
   Time removes the `SCI_REPLACESEL` and `SCI_ADDTEXT` its insertion recorded (4626-4641).
3. **Find/Replace.** `FindReplaceDlg::saveInMacro` (`N/ScintillaComponent/FindReplaceDlg.cpp:4382`,
   called at 2151-2717) sends type-3 steps through `NppBigSwitch.cpp:1673-1679`. Tessera has no
   Find dialog until M3: nothing records them, and a macro holding one is refused (MACRO-STEP-1).

Two gaps in Notepad++'s own lists matter for fixtures: Scintilla records `SCI_LINEINDENT`,
`SCI_LINEDEDENT`, `SCI_LINEREVERSE` and `SCI_CUTALLOWLINE`, which `isMacroable`
(`N/WinControls/shortcut/shortcut.cpp:925-1057`) does not accept, so Notepad++ records them and
skips them at playback (1069-1070). `isMacroable` accepts `SCI_SETCARETLINEBACKALPHA` and
`SCI_SETVIRTUALSPACEOPTIONS`, which Scintilla never records; they reach a macro only from a file.
Tessera keeps both behaviors: record what Scintilla records, play what `isMacroable` accepts.

## How Tessera captures the same

| Stream | Source in Tessera | Proven by |
|---|---|---|
| Menu commands | The `NppCommand` funnel (`crates/tessera/src/menus.rs`, `run`): after the command performs, a recordable id is appended. Covers the menu bar and every Notepad++ shortcut, since both dispatch `NppCommand`. | `funnel_binding_is_found_for_its_menu_item` (command_seams) |
| Editor keys | `App::observe_keystrokes` (`Z/gpui/src/app.rs:2705`): a keystroke whose resolved action is a Zed editor action in the table below, while a pane editor holds focus, becomes that action's SCI step. These are the base layer's keys (`keymap-base.json`: arrows, Home/End, Backspace, Delete, Enter, Tab), which dispatch Zed actions without `NppCommand`. | `observer_sees_pane_editor_motion_only` (command_seams) |
| Typed text | `EditorEvent::InputHandled` (`Z/editor/src/input.rs:2917`) on a pane editor becomes `SCI_REPLACESEL`, and a lone `\n`/`\r` becomes `SCI_NEWLINE` as Notepad++ does. | `typed_text_arrives_as_input_handled` (command_seams) |

The streams cannot double-record. A key bound to `NppCommand` is recorded by the funnel only, even
when a Zed action performs it, because the observer ignores `NppCommand`. Typed text has no
resolved action.

**Not captured, and why:**

- **IME composition.** Zed emits `InputHandled` for marked text too (`Z/editor/src/input.rs:3000`).
  Scintilla drops tentative input. Tessera records the committed text only, which needs a test
  with marked text before it is relied on.
- **Mouse.** Clicks and drags set the selection without a message in Scintilla too, so Notepad++
  records nothing, and neither does Tessera. A context-menu command that dispatches a Zed action
  directly, not `NppCommand`, is not recorded. Notepad++ records its context menu through
  `WM_COMMAND`. Tessera's context menu is Zed's, which is a known gap until it is rebuilt from
  `contextMenu.xml` (M7).
- **Fields that are not pane editors.** The search bar, pickers and prompts are excluded, as
  MACRO-REC-1 requires (`search_bar_typing_not_recorded`).
- **Find/Replace steps.** Type 3, see above.
- **Zed-only behaviour while recording.** Autoclosed brackets and auto-indent come from Zed, not
  from a recorded message. Playback re-inserts the typed text through the same input path, so
  they recur, as Notepad++'s `SCN_CHARADDED` after each text step does (`shortcut.cpp:1092-1106`).
  This is approximate, not byte-exact.

## The SCI↔Zed table (the plan's core)

Each class is a reading of the sources, not yet a measurement. The red-team experiment (20 macros
captured on the reference build) needs a Windows Notepad++, which this session does not have. Each
row gets a fixture test before it ships.

- **exact:** same edit and caret.
- **approx:** same intent, but a known difference.
- **none:** no Zed counterpart. Recording keeps the step and playback refuses the macro.

| Scintilla messages | Zed / Tessera | Class | Difference |
|---|---|---|---|
| `SELECTALL` | pure `SetSelection(0,Length)` port | exact | anchor at length, caret at 0 (`exact_rows_match_scintilla`) |
| `REPLACESEL` | `HandleInput` | approx | none since Zed's bracket wrapping is off (EDIT-PAIR-1, `typed_text_matches_replacesel`) |
| `ADDTEXT`, `INSERTTEXT`, `APPENDTEXT`, `FORMFEED`, `CLEARALL`, `GOTOLINE`, `GOTOPOS`, `NEWLINE` (with the document's EOL) | buffer edits and `change_selections` in Tessera, `SelectAll`, `Newline` | exact | — |
| `CHARLEFT/RIGHT`, `…EXTEND` | pure `SelectionMove` port | exact | one UTF-8 scalar; nonempty ranges collapse to the corresponding edge |
| `HOME`, `LINEEND`, their `EXTEND`s; `DOCUMENTSTART/END` | pure horizontal/document move port | exact | main index and direction follow Scintilla |
| `DOCUMENTSTART/ENDEXTEND` | refused | none | Scintilla can retain overlapping selections and rebuild rectangles; Zed cannot represent that state |
| `VCHOME`, `VCHOMEEXTEND` | pure `VCHomePosition` port | exact | toggles only at the first nonblank, including all-blank lines |
| `HOMEDISPLAY`, `LINEENDDISPLAY`, `VCHOMEDISPLAY`, `…EXTEND` | refused | none | needs Scintilla display-line geometry; a later delete can act on different text |
| `HOMEWRAP`, `LINEENDWRAP`, `VCHOMEWRAP`, `…EXTEND` | their plain forms on the pure model | exact on an unwrapped, unfolded view | refused while word wrap is on or lines are folded (`a_wrapped_view_refuses_vertical_moves`) |
| `WORDLEFT/RIGHT`, `WORDLEFTEND`, `WORDRIGHTEND`, `…EXTEND` | pure `NextWordStart/End` port | exact with default UTF-8 classes | same defaults as word deletes; stops at line ends; M1/M4 encoding/custom-word overrides remain outstanding |
| `WORDPARTLEFT/RIGHT` and `EXTEND` | pure `WordPartLeft/Right` port | exact with default word characters | ASCII case/digit/punctuation runs, consecutive non-ASCII scalars |
| `LINEUP/DOWN`, `PAGEUP/DOWN`, their `EXTEND`s | `npp_core::macros::model::vertical`, `Step::Model` | approx | x is the display column (tab stops, East Asian wide as two), not Scintilla's pixel x; the page is the editor's whole rows less one; no scroll position; refused while word wrap is on or lines are folded (`view_motion_fixtures_match_scintilla`) |
| `STUTTEREDPAGE*`, `PARAUP/DOWN`, their `EXTEND`s | refused | none | the scroll position, and folded lines for paragraphs |
| `…RECTEXTEND` (9), `SETSELECTIONMODE` | refused | none | Scintilla rectangle geometry/virtual space is absent |
| `DELLINELEFT/RIGHT`, `LINEDELETE`, `DELETEBACK`, `DELETEBACKNOTLINE`, `CLEAR` | `npp_core::macros::model::apply`, applied as `Step::Model` | exact for LF, no virtual space | `DelWordOrLine`, `LineDelete`, `ClearSelection`, `DelCharBack`; selection direction, creation order and main index preserved |
| `DELWORDLEFT`, `DELWORDRIGHT`, `DELWORDRIGHTEND` | Tessera: `DelWordOrLine` on Scintilla's word classes (`npp_core::char_class`) | approx | UTF-8 classes in every document; Notepad++'s custom word characters not read yet |
| `TAB`, `BACKTAB` | pure `Editor::Indent` port, `Step::Model` | exact for current settings | document tab width/use-tabs; Scintilla default tabIndents=true, Notepad++ default backspaceUnindents=false until M4 reads overrides; both flags tested |
| `LINEDUPLICATE`, `SELECTIONDUPLICATE`, `MOVESELECTEDLINESUP/DOWN`, `LINETRANSPOSE` | `DuplicateLineDown`, `DuplicateSelection`, `MoveLineUp/Down`, Tessera swap of two lines | exact | — |
| `UPPERCASE`, `LOWERCASE` | `ConvertToUpperCase/LowerCase` | approx | Unicode case rules differ from Scintilla's per-encoding mapping |
| `CUT`, `COPY` | pure `Cut`/`Copy` port, `Step::Model`; plain-text clipboard | exact for text and clipboard text | an empty selection does nothing; several ranges each end with the EOL; line breaks are the document's EOL (`copy_keeps_crlf`); no rectangular clipboard marker (`cut_and_copy_match_scintilla`) |
| `PASTE`, `COPYALLOWLINE` | `Paste`, `Copy` (Zed copies the line on an empty selection) | exact | — |
| `LINECUT`, `LINECOPY` | Tessera: the caret's line, EOL included, to the clipboard | exact | — |
| `SCROLLTOSTART/END`, `LINESCROLLUP/DOWN`, `VERTICALCENTRECARET` | Tessera scroll, `ScrollCursorCenter` | exact | they move the view, not the text |
| `SEARCHANCHOR`, `SEARCHNEXT`, `SEARCHPREV` | Tessera: a search from the anchor with Scintilla's flags | approx | regex flavor (Boost vs Zed's) |
| `CANCEL` | pure Cancel port (`Editor.cxx:4061-4069`), `Step::Model` | exact | keeps main anchor/caret; drops additional stream ranges; preserves rectangle rows |
| `EDITTOGGLEOVERTYPE` | — | none | Zed has no overtype |
| `SETCARETLINEBACKALPHA`, `SETVIRTUALSPACEOPTIONS` | ignored | exact | cosmetic, and from files only |

## Order of work, each its own commit with failing tests first

1. **Pure half** (`npp_core`):
   - the step type and the SCI table as data;
   - the `\n`/`\r` → `SCI_NEWLINE` rule, with the CR LF pair;
   - the Insert Date Time erasure.
   - Tests: `newline_steps_normalize_as_notepad`, `datetime_drops_its_text_steps`.
2. **Recording:**
   - Start, Stop and Toggle, menu state (Start and Stop greyed as in `NppCommands.cpp:1444-1474`);
   - the funnel append;
   - the observer and `InputHandled` capture, pane editors only.
   - Tests: `recording_matches_fixture` (typed text, arrows, a menu command, Cut/Copy/Paste as SCI), `search_bar_typing_not_recorded`, `marked_text_is_not_recorded`.
3. **Playback:**
   - steps through `playback.rs`, refused whole on a `none` or type-3 step;
   - nothing while recording (1476-1481).
   - Tests: `unmapped_step_refuses_macro`, `playback_replays_the_recording`, `playback_is_one_undo_per_document` (already a seam).

## Open questions for the coordinator

- **Refusal or skip.** A `none` step refuses the whole macro (MACRO-STEP-1's deviation). Keep it, or play the rest, as Notepad++ does for an unmacroable step?
- **Context menu.** Is the Zed context-menu gap acceptable until M7?
