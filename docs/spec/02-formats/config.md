# 02 — `config.xml` (M7)

Owner of the format in Notepad++ v8.9.9 (`P/` = `PowerEditor/src/`): `NppParameters::load`
(`P/Parameters.cpp:1495-1517`) opens it; the readers are `feedGUIParameters` (`:6036-7149`),
`feedScintillaParam` (`:7151-7355`), `feedFindHistoryParameters` (`:3927-4040`),
`feedFileListParameters` (`:3757-3777`), `feedProjectPanelsParameters` (`:3834-3851`) and
`feedFileBrowserParameters` (`:3785-3830`); the
writers are `createXmlTreeFromGUIParams` (`:7624-8298`), `writeScintillaParams` (`:7484-7622`),
`writeFindHistory` (`:8306-8382`), `writeRecentFileHistorySettings` and `writeHistory`
(`:5532-5550`, `:5729-5745`), `writeProjectPanelsSettings` (`:5646-5672`) and
`writeFileBrowserSettings` (`:5677-5720`). Tessera's code is
`npp_core::formats::config`; the field table below is generated from its `FIELDS`.

## Location and load (CFG-LOAD-1)

- `<settings>/config.xml`, read and written only through the settings door
  (`safe_save::settings::Root`, [03-editing.md](../03-editing.md), "The settings door").
- A missing file: Notepad++ copies `config.model.xml` from its program folder
  (`:1500-1504`), but v8.9.9 ships no such file, so it starts from `NppGUI`'s member defaults
  (`P/Parameters.h:719-971`) and writes the file at exit. Tessera starts from the same defaults.
- A file that does not load (malformed XML, not UTF-8, over the bounds below, no
  `<NotepadPlus>`): Notepad++ keeps the defaults and says nothing (`:1508-1513`), then its exit
  write replaces the file. Tessera keeps the defaults, shows a notice naming the file and the
  error, and does not write over that file until the user changes a preference (CFG-DEV-3).

## Bounds (CFG-BOUND-1)

The other formats' caps (`formats::MAX_FILE_BYTES`, 64 levels of nesting, 256 attributes per
element, a million nodes and attributes in all). Lists stop where Notepad++'s readers stop:
30 recent files (`NB_MAX_LRF_FILE`, `:3769`), 30 find paths, 20 filters, 30 finds and 30 replaces
(`:78-81`, `:3934-3994`). A list is read only when its `nbMaxFindHistory*` bound is above 0
(`:3934`).

## Reader (CFG-READ-1..6)

1. **Kinds.** Each field follows one of the reader's helpers (`:716-805`):
   `getBoolAttribute` takes exactly `yes` or `no` (`show`/`hide`, `docked`/`undocked` where
   named) and otherwise keeps the value when the call passes the member as default, or gives
   `no` when it passes none; `getRangeDefaultAttribute` keeps the value outside its range;
   `getRangeClampAttribute` clamps a value other than the current one; pugixml's integer parse
   reads the leading number (`" 5x"` is 5, `"abc"` is 0). An absent attribute keeps the value
   unless the call names another default (the table's Rule column).
2. **Order.** `<GUIConfig>` entries are read in file order, so a repeated entry's later values win;
   `<FindHistory>`, `<History>`, `<ProjectPanels>`, `<FileBrowser>` and `<GUIConfigs>` are each
   the first of their name (`firstChildElement`).
3. **Groups.** `TabBar`'s thirteen flags (`:6118-6166`), `UserDefineDlg`'s text and position
   (`:6370-6424`) and the `AppPosition` / `FindWindowPosition` rectangles (`:6442-6504`) are all or
   nothing: one absent or bad value keeps them all. A rectangle value that `std::stoi` cannot
   read throws in Notepad++; Tessera keeps the rectangle (CFG-DEV-4).
4. **First child.** `SmartHighLight`, `TagsMatchHighLight` and `noUpdate` read nothing without a
   first child (`if (n)`, `:6279`, `:6293`, `:6848`). An entry's text is its first child's value,
   of any node type (an element there reads as empty).
5. **Old spellings, consumed.** `MaitainIndent` is read as `MaintainIndent` (`:6243`);
   `Searching stopFillingFindField` sets both fill options (`:6980-6987`);
   `ScintillaPrimaryView currentLineHilitingShow` wins over `currentLineIndicator`
   (`:7252-7262`); `isChangeHistoryEnabled="yes"` is 1 (`:7163-7170`). These are not written
   back, so they cannot override a later change. The later layout's
   `FindHistory incrementalSearchBarAtTop` sets the `Searching` field (00-overview, writer rule).
6. **Special rows** (Rule "see CFG-READ"): `TabSetting size` 0 and -1 are 4 (`:6429-6431`);
   `URL` is `std::stoi`, 0–4 taken, other numbers kept, no number 2 (`:6311-6336`);
   `noUpdate`'s text sets `autoUpdateMode` to 0 for `yes` and 1 otherwise, then a present
   `autoUpdateMode` other than -1 wins, clamped to 0–2 (`:6845-6869`); `NewDocDefaultSettings
   format` outside 0–2 is 0 (`:6519-6537`); `encoding` 0 (ANSI) is 1 (UTF-8 with BOM) and
   `openAnsiAsUTF8` is always `no`, the UTF-8 system code page branches Tessera runs (ADR 0006,
   `:6540-6569`); `langsExcluded grN` takes 0–255 (-1 and above 255 give 0), adds those language
   bits to the excluded ones, and drops `L_EXTERNAL` (97) and after (`:6585-6714`, `:8473-8476`);
   `delimiterSelection` takes 1–255 (`:6907-6919`); `DarkMode colorTone` is 0–6 or 32, else 0
   (`:7043-7049`); an empty `darkThemeName` is `DarkModeDefault.xml` (`:7068-7070`);
   `edgeMultiColumnPos` keeps only spaces and digits (anything else gives none), and numbers of
   one to four digits (`Common.cpp:851-880`); `nbMaxFindHistory*` above their bounds are the
   bounds (`:3931-3933`); `History customLength` is at most 259 (`:3765-3766`).

## Writer (CFG-WRITE-1..2)

1. **Layout.** The entries in the writer's order (`:7670-8291`), each entry's attributes in the
   order it sets them, then its text, in the bytes `formats::xml` writes for every Notepad++ file
   (four-space indent, CR LF). Two rows are written from others: `noUpdate`'s text is `yes` when
   `autoUpdateMode` is 0 (`:7806`), and `columnSel2MultiEdit` is `yes` only with
   `multiSelection` (`:7618-7619`); the model holds them as written. `shortcutsXmlHMAC` is written
   only when it holds a value (`:8191-8196`). `<ProjectPanels>` always has the three panels
   (`:5667-5672`).
2. **Unknowns kept.** Notepad++ deletes `<GUIConfigs>` and writes it anew (`:7660-7666`), losing
   what it does not know. Tessera writes, after the known entries, each known entry's unknown
   attributes and children, then the unknown entries (another name, no name, comments,
   `DockingManager`) in file order. Other elements of `<NotepadPlus>` (a repeated section), the
   root's attributes and top-level comments stay where they were. Missing sections are added in
   the order `FindHistory`, `History`, `ProjectPanels`, `FileBrowser` (once there is one),
   `GUIConfigs`.
3. **`<ColumnEditor>`** (EDIT-COLED-2) is read as `feedColumnEditorParameters` reads it
   (`:3855-3925`): with no `<text>` nothing after it is read, a number below 0 is none. It is
   written as `writeColumnEditorSettings` writes it (`:5554-5644`), where it was, with its unknown
   attributes and children kept. A file without one gets one, last, only once the Column Editor
   has been used; Notepad++ writes it at every exit.

4. **`<FileBrowser>`** (FAW-CONFIG-1, Folder as Workspace for the next launch) is read as
   `feedFileBrowserParameters` reads it (`:3785-3830`): a non-empty `latestSelectedItem`, each
   `<root>` with a non-empty `foldername`, its `<expanded path>`s kept when non-empty, under the
   root and not seen before, ignoring case. It is written as `writeFileBrowserSettings` writes
   it (`:5677-5720`): with roots, `latestSelectedItem` and each root with its expanded paths
   sorted; with none, an empty element. It stays where it was, with its unknown attributes and
   children kept (Notepad++ drops them); Notepad++ sorts UTF-16 strings and Tessera UTF-8 ones,
   which order differently only between characters past U+FFFF and U+E000-U+FFFF. A file
   without one gets one only once the panel was launched (07-panels, FAW-CONFIG-1).

## Deviations

- **CFG-DEV-1.** `openAnsiAsUTF8` starts `no`: Notepad++'s member starts true
  (`Parameters.h:500`) but its reader always turns it off on the UTF-8 code page, so its first
  `yes` never takes effect.
- **CFG-DEV-2.** A delimiter of 128–255 is written as that number. Notepad++ stores it in a signed
  `char` and writes a negative number (`:8101-8102`), which its next read drops; the number Tessera
  writes is read by Notepad++ as the same character.
- **CFG-DEV-3.** A file that does not load gives a notice and is not overwritten silently
  (CFG-LOAD-1).
- **CFG-DEV-4.** A rectangle value `std::stoi` cannot read keeps the rectangle instead of throwing.
- **CFG-DEV-5.** `NewDocDefaultSettings format` is 2 (Unix) when absent or outside 0–2, and starts
  at 2. Notepad++'s reader gives `osdefault` there (`:6519-6537`), which is Windows (0) on Windows;
  on macOS the system's EOL is Unix (ENC-EOL-1). A 0 written by Notepad++ stays Windows.
- **CFG-DEV-6.** `Backup isSnapshotMode` starts `no`, and a file without the attribute reads
  `no`: Notepad++'s member starts true (`Parameters.h:870`). Owner decision, 2026-11-19: Tessera's
  quit asks about unsaved work by default (ADR 0015). A file that says `yes`, Notepad++'s own
  among them, turns snapshots on: quit then asks nothing and the unsaved text is restored at
  launch (VIEW-SNAP-1, VIEW-QUIT-1, VIEW-LAUNCH-1 in [03-editing.md](../03-editing.md)).
- **CFG-DEV-7.** Encoding > ANSI is this Mac's Windows code page; recorded in
  [05-encodings.md](../05-encodings.md) (ENC-SYS-1).
- **CFG-DEV-8.** `URL` and `uriCustomizedSchemes`: a double click opens only http, https, ftp,
  ftps, sftp and mailto links at once; other links are asked about first, and a `file://` link to
  a folder, an application, a program or a file macOS runs or follows when opened (`.command`,
  `.webloc` and the other types listed there) is refused (EDIT-URL-1 in [03-editing.md](../03-editing.md)).
- **CFG-DEV-9.** Show Non-Printing Characters (`_npcShow`) does not hide a bidi control (U+061C,
  U+200E, U+200F, U+202A-202E, U+2066-2069) or a Unicode tag character (U+E0000-E007F): they are
  always drawn as their abbreviation ("TAG" for a tag), against Trojan Source (CVE-2021-42574);
  a character Tessera gives no label keeps Zed's visible placeholder rather than Scintilla's
  plain glyph (VIEW-NPC-1 in [06-commands.md](../06-commands.md)). One exception: the tags of the
  three RGI emoji tag sequences draw as the emoji: U+1F3F4, then `gbeng`, `gbsct` or `gbwls` in
  tags, then U+E007F (England, Scotland, Wales; Unicode's `emoji-sequences.txt` lists no other
  RGI_Emoji_Tag_Sequence; `npp_core::symbols::in_emoji_tag_sequence`). Only that list is exempt,
  not every well-formed subdivision code (UTS #51 Annex C): any code drawn invisibly could spell
  hidden text behind the flag, as `abcdef` would, so every other tag run stays labelled.
- **CFG-DEV-10.** A snapshot of a code page document stores its text as UTF-8, in its own line
  endings, and `session.xml`'s `encoding` names the code page; launch restore reads it as UTF-8
  into the document, unsaved, in that code page. Notepad++ converts the payload into the code page
  (`Buffer.cpp:1365-1380`), which turns a character the code page lacks into another, so an
  unsaved "€✓" in a cp1252 document came back as "€?". Main-session decision, 2026-11-20. A
  payload that would not read back as its document's text is not written, and quit asks about
  that document (session.md, Snapshots). Payloads stay Tessera's own: their paths are this Mac's,
  which Notepad++ never reads.
- **CFG-DEV-11.** Replace in Files leaves a closed file as it is when its code page lacks a
  character of the replaced text, and lists it as not replaced with the reason (04-search.md).
  Notepad++ saves it with the code page's best fit or default character (`saveBuffer`,
  `Notepad_plus.cpp:2139`; `Buffer.cpp:1623-1638`). This follows Tessera's rule that no save
  writes a substitute unasked (05-encodings.md ENC-SAVE-1, MAC-SAVE-1); a closed file has no
  one to ask. Main-session decision, 2026-11-20.
- **CFG-DEV-12.** Each `<File>` of `session.xml` with a payload carries `tesseraFormat`, the
  document's Unicode mode and EOL mode as two words (`utf8-bom crlf`, `utf8 lf`, `ansi none`;
  `npp_core::formats::session::PayloadFormat`), and launch restore gives the document that mode,
  that EOL mode, the code page of `encoding`, and each break's own ending from the payload, all
  unsaved. Notepad++ keeps no format in the session: it reads the payload's BOM and detects its
  line endings again (`loadSession`, `NppIO.cpp:2570-2620`), so an unsaved CRLF→LF conversion
  came back CRLF, and a BOM-less mode or the EOL mode of a document without a break was lost.
  Notepad++ ignores the attribute; a session without it restores the payload's own format.
  Main-session decision, 2026-11-20 (`restore_keeps_every_unsaved_format`,
  `tessera_format_round_trips`).
- `DockingManager` is kept as written, except Folder as Workspace's `PluginDlg`
  (`pluginName="Notepad++::InternalFunction"`, `id="44085"`): a run that launched the panel sets
  its `isVisible` at exit, or adds the entry before `ActiveTabs` (or the whole element, with
  Notepad++'s default sizes of 200) when the file lacks it (FAW-CONFIG-2 in
  [07-panels.md](../07-panels.md); `insertDockingParamNode`, `Parameters.cpp:8384-8420`). Tessera
  has no other docking panels to write the rest from.
- `nextUpdateDate` is kept as written; Notepad++ normalizes it through `Date` (`:9268-9300`),
  which only its updater reads.

## Applied (CFG-APPLY-1)

`crates/tessera/src/preferences.rs` reads the file at start-up and maps each honored field to the
Zed setting with that knob, in Zed's user settings; the field table's last column names it.

| Field | Zed setting or Tessera effect | Notepad++ |
|---|---|---|
| `TabSetting size` | `tab_size` | `ScintillaEditView.cpp:4446-4449` |
| `TabSetting replaceBySpace` | `hard_tabs`, its opposite | `ScintillaEditView.cpp:4448` |
| langs.xml `tabSettings` | `languages.<Zed name>.tab_size` and `hard_tabs` | `ScintillaEditView.cpp:4438-4442` |
| `MaintainIndent` | `auto_indent`: 0 `none`, 1 `preserve_indent`, 2 `syntax_aware` | `Notepad_plus.cpp:3837-3886` |
| `ScintillaPrimaryView Wrap` | `soft_wrap`: `editor_width` or `none` | `Notepad_plus.cpp:394-395` |
| `ScintillaPrimaryView lineNumberMargin` | `gutter.line_numbers` | `Notepad_plus.cpp:354-355` |
| `Caret width` | `cursor_shape`: 0–3 `bar`, 4 and 5 `block` | `NppBigSwitch.cpp:1981-2000` |
| `Caret blinkRate` | `cursor_blink`: off at 0 | `NppBigSwitch.cpp:2130-2131` |
| `NewDocDefaultSettings format`, `encoding` | a new document's EOL and encoding | `Buffer.cpp:107-114` |
| `auto-completion autoCAction`, `autoCBrief` | what typing lists: nothing, keywords, words, both | `AutoCompletion.cpp:1074-1082` |
| `auto-completion triggerFromNbChar` | the word length that opens the list | `AutoCompletion.cpp:1072` |
| `auto-completion autoCIgnoreNumbers` | EDIT-AC-1's "Ignore numbers" | `AutoCompletion.cpp:474` |
| `wordCharList useDefault`, `charsAdded`; `delimiterSelection` | Word edges and ⌘+double-click (EDIT-WORD-1, chapter 03) | `ScintillaEditView.cpp:1610-1654`, `NppNotification.cpp:230-375` |
| `History nbMaxFile`, `inSubMenu`, `customLength`, `<File>`; `CheckHistoryFiles` | File > Recent Files (FILE-RECENT-1, chapter 06) | `lastRecentFileList.cpp`, `Notepad_plus.cpp:676-691` |

- The tab, indent and wrap values go to every Zed language Tessera maps a Notepad++ language to
  (`highlight::zed_language`), not only to the defaults: Zed ships its own per-language values
  (Go's `hard_tabs`, `assets/settings/default.json:2496-2498`), which would otherwise stand in for
  Notepad++'s global ones. A langs.xml `tabSettings` reaches only the Zed language its Notepad++
  language maps to; a language Tessera paints as Plain Text in Zed gets the global values (gap:
  Zed has no per-buffer tab setting).
- Not applied yet, each kept as read: the caret's line width and blink period (Zed has one of
  each), `backspaceUnindent`, `codepage`, Backup and snapshots, session restore, and MISC
  (each Preferences control's reason, PREF-CTRL-2).

## Fields (CFG-FIELD-1)

Generated from `npp_core::formats::config::FIELDS` (`config_doc_is_current`;
`TESSERA_UPDATE_CONFIG_DOC=1` rewrites it). Read is the reader branch, Write the writer block.
"Kept, no effect" fields are read and written so the file round-trips; "applied" names what the
field changes in Tessera.

<!-- fields:begin -->
| Entry | Field | Rule | Default | Read | Write | Tessera |
|---|---|---|---|---|---|---|
| ToolBar | `visible` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: Tessera has no toolbar |
| ToolBar | `fluentColor` | 0–9, else kept | `0` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: Tessera has no toolbar |
| ToolBar | `fluentCustomColor` | int | `0` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: Tessera has no toolbar |
| ToolBar | `fluentMono` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: Tessera has no toolbar |
| ToolBar | (text) | one of `small` `large` `small2` `large2` `standard`, else `standard` | `standard` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: Tessera has no toolbar |
| StatusBar | (text) | `show`/`hide`, else kept | `show` | `Parameters.cpp:6097` | `:7720` | kept, no effect yet: the status bar shows unless a Post-It window hides it (12-macos-integration, View › Post-It) |
| TabBar | `dragAndDrop` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `drawTopBar` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `drawInactiveTab` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `reduce` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `closeButton` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `pinButton` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `showOnlyPinnedButton` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `buttonsOninactiveTabs` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `doubleClick2Close` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `vertical` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `multiLine` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `hide` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `quitOnEmpty` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| TabBar | `tabCompactLabelLen` | clamped 0–257 | `0` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Zed draws the tabs |
| ScintillaViewsSplitter | (text) | one of `vertical` `horizontal` | `vertical` | `Parameters.cpp:6354` | `:7751` | kept, no effect yet: Zed's pane split |
| UserDefineDlg | `position` | `docked`/`undocked`, else kept; all or none | `docked` | `Parameters.cpp:6370` | `:7758` | kept, no effect on macOS: the UDL editor is a window, not a docked panel |
| UserDefineDlg | (text) | `show`/`hide`, else kept; all or none | `hide` | `Parameters.cpp:6370` | `:7758` | kept, no effect on macOS: the UDL editor is a window, not a docked panel |
| TabSetting | `replaceBySpace` | `yes`/`no`, else no | `no` | `Parameters.cpp:6426` | `:7766` | applied: Zed's `hard_tabs` is its opposite, where langs.xml sets no `tabSettings` |
| TabSetting | `size` | see CFG-READ | `4` | `Parameters.cpp:6426` | `:7766` | applied: Zed's `tab_size`, where langs.xml sets no `tabSettings` (`ScintillaEditView.cpp:4436-4451`) |
| TabSetting | `backspaceUnindent` | `yes`/`no`, else no | `no` | `Parameters.cpp:6426` | `:7766` | kept, no effect yet: Zed has no backspace-unindent setting |
| AppPosition | `x` | `stoi`, all or none | `0` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `y` | `stoi`, all or none | `0` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `width` | `stoi`, all or none | `1024` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `height` | `stoi`, all or none | `700` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `isMaximized` | `yes`/`no`, else no | `no` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| FindWindowPosition | `left` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | kept, no effect on macOS: Tessera's find bar is in the window |
| FindWindowPosition | `top` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | kept, no effect on macOS: Tessera's find bar is in the window |
| FindWindowPosition | `right` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | kept, no effect on macOS: Tessera's find bar is in the window |
| FindWindowPosition | `bottom` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | kept, no effect on macOS: Tessera's find bar is in the window |
| FindWindowPosition | `isLessModeOn` | `yes`/`no`, else no | `no` | `Parameters.cpp:6473` | `:7786` | kept, no effect on macOS: Tessera's find bar is in the window |
| FinderConfig | `wrappedLines` | `yes`/`no`, else no | `no` | `Parameters.cpp:6506` | `:7797` | kept, no effect yet: the search results panel keeps its own defaults |
| FinderConfig | `purgeBeforeEverySearch` | `yes`/`no`, else no | `no` | `Parameters.cpp:6506` | `:7797` | kept, no effect yet: the search results panel keeps its own defaults |
| FinderConfig | `showOnlyOneEntryPerFoundLine` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6506` | `:7797` | kept, no effect yet: the search results panel keeps its own defaults |
| FinderConfig | `FiF_ignoreunsavedChangesInOpenedFiles` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6506` | `:7797` | kept, no effect yet: the search results panel keeps its own defaults |
| noUpdate | (text) | see CFG-READ | `no` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| noUpdate | `intervalDays` | int | `15` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| noUpdate | `nextUpdateDate` | string | `20080426` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| noUpdate | `autoUpdateMode` | see CFG-READ | `1` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| Auto-detection | (text) | one of `yesOld` `autoOld` `Update2EndOld` `autoUpdate2EndOld` `yes` `auto` `Update2End` `autoUpdate2End`, else `no` | `yes` | `Parameters.cpp:6170` | `:7860` | kept, no effect yet: VIEW-EXT-1 decides reloads |
| CheckHistoryFiles | (text) | `yes`/`no`, else no | `no` | `Parameters.cpp:6349` | `:7866` | applied: `yes` drops a recent file that is gone at launch (FILE-RECENT-1, `Notepad_plus.cpp:684-691`) |
| TrayIcon | (text) | one of `no` `0` `yes` `1` `2` `3`, else `0` | `0` | `Parameters.cpp:6200` | `:7872` | kept, no effect on macOS: no tray (windows-mapping) |
| MaintainIndent | (text) | one of `yes` `no` `0` `1` `2`, else `1` | `1` | `Parameters.cpp:6242` | `:7880` | applied: Zed's `auto_indent`, 0 `none`, 1 `preserve_indent`, 2 `syntax_aware` (`Notepad_plus.cpp:3837-3886`) |
| TagsMatchHighLight | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6290` | `:7886` | applied: the tag at the caret and its match light in XML, HTML, PHP, ASP and JSP, and with `TagAttrHighLight` its attributes (EDIT-TAG-1, `matching::tests::the_tag_at_the_caret_lights_with_its_match`) |
| TagsMatchHighLight | `TagAttrHighLight` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6290` | `:7886` | applied: the tag at the caret and its match light in XML, HTML, PHP, ASP and JSP, and with `TagAttrHighLight` its attributes (EDIT-TAG-1, `matching::tests::the_tag_at_the_caret_lights_with_its_match`) |
| TagsMatchHighLight | `HighLightNonHtmlZone` | `yes`/`no`, else no | `no` | `Parameters.cpp:6290` | `:7886` | kept, no effect in Notepad++ either: 8.9.9 reads and writes it (`Parameters.cpp:6297`, `:7888`) and nothing uses it |
| RememberLastSession | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6222` | `:7893` | applied: quit writes `session.xml` and launch restores it (VIEW-QUIT-1, VIEW-LAUNCH-1) |
| KeepSessionAbsentFileEntries | (text) | `yes`/`no`, else no | `no` | `Parameters.cpp:6227` | `:7898` | kept, no effect yet: a session entry whose file is gone is left out, as with `no` |
| DetectEncoding | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6232` | `:7903` | kept, no effect yet: detection always runs (05-encodings) |
| SaveAllConfirm | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6237` | `:7908` | kept, no effect yet: Save All saves without asking |
| NewDocDefaultSettings | `format` | see CFG-READ | `2` | `Parameters.cpp:6515` | `:7914` | applied: a new document's EOL (`Buffer.cpp:110`, ENC-EOL-1); 2 when absent (CFG-DEV-5) |
| NewDocDefaultSettings | `encoding` | see CFG-READ | `4` | `Parameters.cpp:6515` | `:7914` | applied: a new document's encoding (`Buffer.cpp:111`, `crates/tessera/src/preferences.rs` `new_document`) |
| NewDocDefaultSettings | `lang` | int, absent 0 | `0` | `Parameters.cpp:6515` | `:7914` | kept, no effect yet |
| NewDocDefaultSettings | `udl` | string, absent `` | "" | `Parameters.cpp:6515` | `:7914` | kept, no effect yet |
| NewDocDefaultSettings | `codepage` | int | `-1` | `Parameters.cpp:6515` | `:7914` | kept, no effect yet: a new ANSI document takes no code page |
| NewDocDefaultSettings | `openAnsiAsUTF8` | see CFG-READ | `no` | `Parameters.cpp:6515` | `:7914` | kept, no effect yet |
| NewDocDefaultSettings | `addNewDocumentOnStartup` | `yes`/`no`, else no | `no` | `Parameters.cpp:6515` | `:7914` | kept, no effect yet |
| NewDocDefaultSettings | `useContentAsTabName` | `yes`/`no`, else no | `no` | `Parameters.cpp:6515` | `:7914` | kept, no effect yet |
| langsExcluded | `gr0` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr1` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr2` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr3` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr4` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr5` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr6` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr7` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr8` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr9` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr10` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr11` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `gr12` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| langsExcluded | `langMenuCompact` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6577` | `:7928` | kept, no effect yet: the Language menu shows every language |
| Print | `lineNumber` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `formFeedPageBreak` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `printOption` | 0–3, else kept | `3` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `headerLeft` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `headerMiddle` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `headerRight` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `footerLeft` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `footerMiddle` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `footerRight` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `headerFontName` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `headerFontStyle` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `headerFontSize` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `footerFontName` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `footerFontStyle` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `footerFontSize` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `margeLeft` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `margeRight` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `margeTop` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Print | `margeBottom` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | kept, no effect yet: File > Print uses the macOS print panel's settings (FILE-PRINT-1) |
| Backup | `action` | 0–2, else kept | `0` | `Parameters.cpp:6751` | `:7945` | kept, no effect yet: Tessera keeps no backup copy on save |
| Backup | `useCustumDir` | `yes`/`no`, else no | `no` | `Parameters.cpp:6751` | `:7945` | kept, no effect yet: Tessera keeps no backup copy on save |
| Backup | `dir` | string, absent `` | "" | `Parameters.cpp:6751` | `:7945` | kept, no effect yet: Tessera keeps no backup copy on save |
| Backup | `isSnapshotMode` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6751` | `:7945` | applied: snapshots and periodic backup (VIEW-SNAP-1); starts `no` (CFG-DEV-6) |
| Backup | `snapshotBackupTiming` | 64-bit unsigned | `7000` | `Parameters.cpp:6751` | `:7945` | applied: the snapshot period in ms, at least 1000 (`Notepad_plus.cpp:8988-8990`) |
| TaskList | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6301` | `:7956` | kept, no effect on macOS: no Ctrl+Tab document switcher |
| MRU | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6306` | `:7961` | kept, no effect on macOS: no Ctrl+Tab document switcher |
| URL | (text) | see CFG-READ | `2` | `Parameters.cpp:6311` | `:7967` | applied: links are marked and a double click opens them unless 0; 2 and 4 underline (03-editing, EDIT-URL-1) |
| uriCustomizedSchemes | (text) | text | `svn:// cvs:// git:// imap:// irc:// irc6:// ircs:// ldap:// ldaps:// news: telnet:// gopher:// ssh:// sftp:// smb:// skype: snmp:// spotify: steam:// sms: slack:// chrome:// bitcoin:` | `Parameters.cpp:6338` | `:7975` | applied: the link schemes after the built-in five (03-editing, EDIT-URL-1) |
| globalOverride | `fg` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| globalOverride | `bg` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| globalOverride | `font` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| globalOverride | `fontSize` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| globalOverride | `bold` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| globalOverride | `italic` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| globalOverride | `underline` | `yes`/`no`, else no | `no` | `Parameters.cpp:6771` | `:7982` | applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`) |
| auto-completion | `autoCAction` | 0–3, else kept | `3` | `Parameters.cpp:6783` | `:7996` | applied: 0 opens no list while typing (EDIT-AC-1, `AutoCompletion.cpp:1047-1084`) |
| auto-completion | `triggerFromNbChar` | clamped 1–9 | `1` | `Parameters.cpp:6783` | `:7996` | applied: the list opens once the word has this many characters (EDIT-AC-1) |
| auto-completion | `autoCIgnoreNumbers` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | applied: EDIT-AC-1's "Ignore numbers" |
| auto-completion | `insertSelectedItemUseENTER` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | kept, no effect yet |
| auto-completion | `insertSelectedItemUseTAB` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | kept, no effect yet |
| auto-completion | `autoCBrief` | `yes`/`no`, else no | `no` | `Parameters.cpp:6783` | `:7996` | applied: with `autoCAction` 1, `yes` lists the API's brief form (`preferences::tests::auto_c_brief_lists_the_brief_api`) |
| auto-completion | `funcParams` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | kept, no effect yet |
| auto-insert | `parentheses` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | kept, no effect yet: Zed's own bracket and quote closing stays |
| auto-insert | `brackets` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | kept, no effect yet: Zed's own bracket and quote closing stays |
| auto-insert | `curlyBrackets` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | kept, no effect yet: Zed's own bracket and quote closing stays |
| auto-insert | `quotes` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | kept, no effect yet: Zed's own bracket and quote closing stays |
| auto-insert | `doubleQuotes` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | kept, no effect yet: Zed's own bracket and quote closing stays |
| auto-insert | `htmlXmlTag` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | kept, no effect yet: Zed's own bracket and quote closing stays |
| sessionExt | (text) | text | "" | `Parameters.cpp:6823` | `:8031` | kept, no effect yet |
| workspaceExt | (text) | text | "" | `Parameters.cpp:6834` | `:8038` | kept, no effect yet |
| MenuBar | (text) | `show`/`hide`, else kept | `show` | `Parameters.cpp:6102` | `:8045` | kept, no effect on macOS: the menu bar is the system's |
| DialogFont | `size` | 16-bit unsigned | `8` | `Parameters.cpp:6107` | `:8052` | kept, no effect on macOS: dialogs use the system font |
| DialogFont | `fontName` | string, absent `MS Shell Dlg` | `MS Shell Dlg` | `Parameters.cpp:6107` | `:8052` | kept, no effect on macOS: dialogs use the system font |
| Caret | `width` | int | `1` | `Parameters.cpp:6436` | `:8060` | applied: 0–3 Zed's `bar` cursor, 4 and 5 `block` (`NppBigSwitch.cpp:1981-2000`); Zed's bar has one width |
| Caret | `blinkRate` | int | `600` | `Parameters.cpp:6436` | `:8060` | applied: 0 turns Zed's `cursor_blink` off (`SCI_SETCARETPERIOD`, `NppBigSwitch.cpp:2130-2131`); Zed's blink has one period |
| openSaveDir | `value` | 0–2, else kept | `0` | `Parameters.cpp:6871` | `:8068` | kept, no effect yet: the open and save panels start where macOS left them |
| openSaveDir | `defaultDirPath` | string, if not empty | "" | `Parameters.cpp:6871` | `:8068` | kept, no effect yet: the open and save panels start where macOS left them |
| openSaveDir | `lastUsedDirPath` | string, if not empty | "" | `Parameters.cpp:6871` | `:8068` | kept, no effect yet: the open and save panels start where macOS left them |
| titleBar | `short` | `yes`/`no`, else no | `no` | `Parameters.cpp:6890` | `:8077` | kept, no effect yet: the window title is Zed's |
| insertDateTime | `customizedFormat` | string, absent `` | `yyyy-MM-dd HH:mm:ss` | `Parameters.cpp:6895` | `:8084` | applied: Edit > Insert > Date Time (customized) (EDIT-DATE-1) |
| insertDateTime | `reverseDefaultOrder` | `yes`/`no`, else no | `no` | `Parameters.cpp:6895` | `:8084` | kept, no effect yet: only the customized format applies (EDIT-DATE-1) |
| wordCharList | `useDefault` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6901` | `:8092` | applied: the word keys, double-click and word commands (EDIT-WORD-1) |
| wordCharList | `charsAdded` | string, absent `` | "" | `Parameters.cpp:6901` | `:8092` | applied: the word keys, double-click and word commands (EDIT-WORD-1) |
| delimiterSelection | `leftmostDelimiter` | see CFG-READ | `40` | `Parameters.cpp:6907` | `:8100` | applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1) |
| delimiterSelection | `rightmostDelimiter` | see CFG-READ | `41` | `Parameters.cpp:6907` | `:8100` | applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1) |
| delimiterSelection | `delimiterSelectionOnEntireDocument` | `yes`/`no`, else no | `no` | `Parameters.cpp:6907` | `:8100` | applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1) |
| largeFileRestriction | `fileSizeMB` | 1–4096, else kept | `200` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `isEnabled` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `allowAutoCompletion` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `allowBraceMatch` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `allowSmartHilite` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `allowClickableLink` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `deactivateWordWrap` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| largeFileRestriction | `suppress2GBWarning` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | kept, no effect yet: large-file mode |
| multiInst | `setting` | 0–2, else kept | `0` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `clipboardHistory` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `documentList` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `characterPanel` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `folderAsWorkspace` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, Folder as Workspace reopens at launch only when `yes` (FAW-CONFIG-2) |
| multiInst | `projectPanels` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `documentMap` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `fuctionList` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `pluginPanels` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| MISC | `fileSwitcherWithoutExtColumn` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `fileSwitcherExtWidth` | int | `50` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `fileSwitcherWithoutPathColumn` | `yes`/`no`, else no | `yes` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `fileSwitcherPathWidth` | int | `50` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `fileSwitcherNoGroups` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `backSlashIsEscapeCharacterForSql` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7002` | `:8143` | applied: the SQL lexer's `sql.backslash.escapes`, every open document restyled (LEX-SQL-1, `highlight::tests::the_sql_backslash_option_restyles_open_documents`) |
| MISC | `writeTechnologyEngine` | 0–5, else kept | `1` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `isFolderDroppedOpenFiles` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: a dropped folder opens its files when `yes` (`folder_workspace::tests::a_drop_is_files_folders_or_refused`) |
| MISC | `docPeekOnTab` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `docPeekOnMap` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `sortFunctionList` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `saveDlgExtFilterToAllTypes` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `muteSounds` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `enableFoldCmdToggable` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `hideMenuRightShortcuts` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| MISC | `isFawSymlinkAllowed` | `yes`/`no`, else kept | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet, or none on macOS (Windows rendering and dialogs) |
| Searching | `monospacedFontFindDlg` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `fillFindFieldWithSelected` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `fillFindFieldSelectCaret` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `findDlgAlwaysVisible` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `confirmReplaceInAllOpenDocs` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `replaceStopsWithoutFindingNext` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `inSelectionAutocheckThreshold` | 0–1024, else kept | `1024` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `fillFindWhatThreshold` | 1–16383, else kept | `1024` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `fillDirFieldFromActiveDoc` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| Searching | `incrementalSearchBarAtTop` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | kept, no effect yet: the Find window keeps its own defaults |
| searchEngine | `searchEngineChoice` | 0–5, else kept | `2` | `Parameters.cpp:6963` | `:8185` | kept; used only when the user runs Search on Internet, never on its own |
| searchEngine | `searchEngineCustom` | string, if not empty | "" | `Parameters.cpp:6963` | `:8185` | kept; used only when the user runs Search on Internet, never on its own |
| shortcutsXmlHMAC | `value` | string, if not empty | "" | `Parameters.cpp:6937` | `:8194` | kept byte for byte: M5's `shortcuts.xml` check reads it |
| MarkAll | `matchCase` | `yes`/`no`, else no | `no` | `Parameters.cpp:6270` | `:8202` | applied: Style all occurrences of token matches case and whole words as these say (`marks::tests::style_all_token_follows_the_mark_all_options`) |
| MarkAll | `wholeWordOnly` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6270` | `:8202` | applied: Style all occurrences of token matches case and whole words as these say (`marks::tests::style_all_token_follows_the_mark_all_options`) |
| SmartHighLight | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6276` | `:8209` | applied: smart highlighting with its match case, whole word, Find-settings and other-view rules (EDIT-SMART-1, `smart_highlight::tests`) |
| SmartHighLight | `matchCase` | `yes`/`no`, else no | `no` | `Parameters.cpp:6276` | `:8209` | applied: smart highlighting with its match case, whole word, Find-settings and other-view rules (EDIT-SMART-1, `smart_highlight::tests`) |
| SmartHighLight | `wholeWordOnly` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6276` | `:8209` | applied: smart highlighting with its match case, whole word, Find-settings and other-view rules (EDIT-SMART-1, `smart_highlight::tests`) |
| SmartHighLight | `useFindSettings` | `yes`/`no`, else no | `no` | `Parameters.cpp:6276` | `:8209` | applied: smart highlighting with its match case, whole word, Find-settings and other-view rules (EDIT-SMART-1, `smart_highlight::tests`) |
| SmartHighLight | `onAnotherView` | `yes`/`no`, else no | `no` | `Parameters.cpp:6276` | `:8209` | applied: smart highlighting with its match case, whole word, Find-settings and other-view rules (EDIT-SMART-1, `smart_highlight::tests`) |
| DarkMode | `enable` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | applied: the dark styles and Zed's dark mode when `yes`, the light when `no` (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`) |
| DarkMode | `colorTone` | see CFG-READ | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorTop` | int, absent 2105376 | `2105376` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorMenuHotTrack` | int, absent 4539717 | `4539717` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorActive` | int, absent 3684408 | `3684408` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorMain` | int, absent 2105376 | `2105376` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorError` | int, absent 176 | `176` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorText` | int, absent 14737632 | `14737632` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorDarkText` | int, absent 12632256 | `12632256` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorDisabledText` | int, absent 8421504 | `8421504` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorLinkText` | int, absent 65535 | `65535` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorEdge` | int, absent 6579300 | `6579300` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorHotEdge` | int, absent 10197915 | `10197915` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `customColorDisabledEdge` | int, absent 4737096 | `4737096` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `enableWindowsMode` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | applied: the styles and Zed's mode follow the system's light or dark mode (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`) |
| DarkMode | `darkThemeName` | see CFG-READ | `DarkModeDefault.xml` | `Parameters.cpp:7040` | `:8224` | applied: the dark styles are read from and saved to `themes/` under this name (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`) |
| DarkMode | `darkToolBarIconSet` | 0–4, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `darkTbFluentColor` | 0–9, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `darkTbFluentCustomColor` | int | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `darkTbFluentMono` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `darkTabIconSet` | 0–2, else kept | `2` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `darkTabUseTheme` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `lightThemeName` | string, absent `` | "" | `Parameters.cpp:7040` | `:8224` | applied: the light styles are read from and saved to `themes/` under this name, `stylers.xml` when empty (STYLE-APPEAR-1, `npp_core::theme::tests::the_dark_mode_fields_choose_the_appearance_and_files`) |
| DarkMode | `lightToolBarIconSet` | 0–4, else kept | `4` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `lightTbFluentColor` | 0–9, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `lightTbFluentCustomColor` | int | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `lightTbFluentMono` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `lightTabIconSet` | 0–2, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| DarkMode | `lightTabUseTheme` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7040` | `:8224` | kept, no effect yet: Zed's theme draws the window chrome, toolbar and tab icons |
| ColorPickerCustomColors | `color0` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color1` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color2` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color3` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color4` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color5` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color6` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color7` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color8` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color9` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color10` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color11` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color12` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color13` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color14` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ColorPickerCustomColors | `color15` | int | `16777215` | `Parameters.cpp:6051` | `:8274` | kept, no effect on macOS: the system colour panel keeps its own |
| ScintillaPrimaryView | `lineNumberMargin` | `show`/`hide`, else kept | `show` | `Parameters.cpp:7151` | `:7484` | applied: Zed's `gutter.line_numbers` (`Notepad_plus.cpp:354-355`) |
| ScintillaPrimaryView | `lineNumberDynamicWidth` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: Zed's `gutter.min_line_number_digits`, 3 when `yes`, else 4 (`ScintillaEditView.cpp:3581-3611`; Zed counts all lines; `preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `bookMarkMargin` | `show`/`hide`, else kept | `show` | `Parameters.cpp:7151` | `:7484` | applied: Zed's `gutter.bookmarks` (`preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `indentGuideLine` | `show`/`hide`, else kept | `show` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Indent Guide; Zed's `indent_guides.enabled` (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `folderMarkStyle` | one of `box` `circle` `arrow` `simple` `none`, else `box` | `box` | `Parameters.cpp:7151` | `:7484` | applied: `none` turns Zed's `gutter.folds` off; the other styles draw as Zed's chevrons (`preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `isChangeHistoryEnabled` | see CFG-READ | `1` | `Parameters.cpp:7151` | `:7484` | applied: 1 and 3 draw the change-history margin, 0 and 2 none (SRCH-CHG-1) |
| ScintillaPrimaryView | `lineWrapMethod` | one of `default` `aligned` `indent`, else `aligned` | `aligned` | `Parameters.cpp:7151` | `:7484` | applied: wrapped rows start at the edge, at the line's indent or one level past it (EDIT-WRAP-1, `preferences::tests::line_wrap_method_maps_to_zed`) |
| ScintillaPrimaryView | `currentLineIndicator` | see CFG-READ | `1` | `Parameters.cpp:7151` | `:7484` | applied: 0 Zed's `current_line_highlight` `none`, 1 `line`, 2 a frame (EDIT-LINE-1; `preferences::tests::current_line_frame_follows_config`) |
| ScintillaPrimaryView | `currentLineFrameWidth` | clamped 1–6 | `1` | `Parameters.cpp:7151` | `:7484` | applied: the frame's width in pixels with `currentLineIndicator` 2 (EDIT-LINE-1; `preferences::tests::current_line_frame_follows_config`) |
| ScintillaPrimaryView | `virtualSpace` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | kept, no effect on macOS: Zed's carets are buffer positions that cannot lie past a line's end, where Scintilla keeps a virtual column on every caret (EDIT-VS-1) |
| ScintillaPrimaryView | `scrollBeyondLastLine` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: Zed's `scroll_beyond_last_line` `one_page` or `off` (`preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `rightClickKeepsSelection` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: a right click in the text keeps the selection (EDIT-SEL-3, `preferences::tests::right_click_keeps_the_selection_when_asked`) |
| ScintillaPrimaryView | `selectedTextForegroundSingleColor` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: selected text takes *Selected text colour*'s foreground (EDIT-SEL-4, `preferences::tests::selected_text_takes_one_colour_when_asked`) |
| ScintillaPrimaryView | `disableAdvancedScrolling` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| ScintillaPrimaryView | `wrapSymbolShow` | `show`/`hide`, else kept | `hide` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Wrap Symbol, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `Wrap` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: Zed's `soft_wrap`, `editor_width` or `none` (`Notepad_plus.cpp:394-395`) |
| ScintillaPrimaryView | `borderEdge` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| ScintillaPrimaryView | `isEdgeBgMode` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: with one edge column, the text past it is painted in Edge colour (EDIT-EDGE-1; `edge::tests::the_background_mode_paints_past_the_column`) |
| ScintillaPrimaryView | `edgeMultiColumnPos` | see CFG-READ | "" | `Parameters.cpp:7151` | `:7484` | applied: Zed's `wrap_guides`, or the background mode with one column and `isEdgeBgMode` (EDIT-EDGE-1; `preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `zoom` | 64-bit int | `0` | `Parameters.cpp:7151` | `:7484` | applied: the buffer font grows by this many points at launch, written back at quit (`view::tests::zoom_is_read_and_written`) |
| ScintillaPrimaryView | `zoom2` | 64-bit int | `0` | `Parameters.cpp:7151` | `:7484` | applied: written equal to `zoom`, since Zed has one buffer font size (VIEW-SYNC-1; `view::tests::zoom_is_read_and_written`) |
| ScintillaPrimaryView | `zoomSync` | `yes`/`no`, else kept | `no` | `Parameters.cpp:7151` | `:7484` | applied: View > Zoom > Synchronize, read and written (`commands::sync::tests::zoom_sync_flips_and_is_kept`) |
| ScintillaPrimaryView | `whiteSpaceShow` | `show`/`hide`, else kept | `hide` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Space and Tab, read at launch and kept on toggle; Zed's `show_whitespaces` `all` or `none` (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `eolShow` | `show`/`hide`, else kept | `hide` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show End of Line, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `eolMode` | 0–3, else kept | `1` | `Parameters.cpp:7151` | `:7484` | applied: the line-end mark in a box or plain, in *EOL custom color* for 2 and 3 (VIEW-EOL-2, `commands::representations::tests::the_eol_mode_draws_the_mark_as_notepad_plus_plus_draws_it`) |
| ScintillaPrimaryView | `npcShow` | `show`/`hide`, else kept | `hide` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Non-Printing Characters, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `npcMode` | 0–2, else kept | `1` | `Parameters.cpp:7151` | `:7484` | applied: a shown non-printing character draws itself, its abbreviation or its code point (VIEW-NPC-3, `commands::representations::tests::the_npc_custom_colour_and_modes_reach_the_editor`) |
| ScintillaPrimaryView | `npcCustomColor` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: shown non-printing characters take *Non-printing characters custom color* (VIEW-NPC-3, `commands::representations::tests::the_npc_custom_colour_and_modes_reach_the_editor`) |
| ScintillaPrimaryView | `npcIncludeCcUniEOL` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: controls and Unicode line ends take `npcMode` and the custom colour too (VIEW-NPC-3, `commands::representations::tests::the_npc_custom_colour_and_modes_reach_the_editor`) |
| ScintillaPrimaryView | `npcNoInputC0` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| ScintillaPrimaryView | `ccShow` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Control Characters & Unicode EOL, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `borderWidth` | clamped 0–30 | `2` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| ScintillaPrimaryView | `smoothFont` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| ScintillaPrimaryView | `paddingLeft` | clamped 0–30 | `0` | `Parameters.cpp:7151` | `:7484` | applied: blank pixels between the gutter and the text (EDIT-PAD-1; `view::tests::padding_narrows_the_text`) |
| ScintillaPrimaryView | `paddingRight` | clamped 0–30 | `0` | `Parameters.cpp:7151` | `:7484` | applied: pixels taken from the wrap width (EDIT-PAD-1; `view::tests::padding_narrows_the_text`) |
| ScintillaPrimaryView | `distractionFreeDivPart` | clamped 3–9 | `4` | `Parameters.cpp:7151` | `:7484` | applied: Distraction Free pads each side by 1/n of the width, Zed's `centered_layout` (`preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `lineCopyCutWithoutSelection` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| ScintillaPrimaryView | `disableSelectedTextDragDrop` | `yes`/`no`, else kept | `no` | `Parameters.cpp:7151` | `:7484` | applied: Zed's selection drag is off (EDIT-SEL-1, `preferences::tests::drag_and_drop_follows_config`) |
| ScintillaPrimaryView | `multiSelection` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: off, a modifier click places one caret (EDIT-SEL-2, `preferences::tests::multi_selection_off_keeps_one_caret`) |
| ScintillaPrimaryView | `columnSel2MultiEdit` | see CFG-READ | `yes` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet |
| FindHistory | `nbMaxFindHistoryPath` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `nbMaxFindHistoryFilter` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `nbMaxFindHistoryFind` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `nbMaxFindHistoryReplace` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `matchWord` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `matchCase` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `wrap` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `directionDown` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `fifRecuisive` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `fifInHiddenFolder` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `fifProjectPanel1` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `fifProjectPanel2` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `fifProjectPanel3` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `fifFilterFollowsDoc` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `searchMode` | 0–2, else kept | `0` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `transparencyMode` | 0–2, else kept | `1` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `transparency` | 1–200, else kept | `150` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `dotMatchesNewline` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `isSearch2ButtonsMode` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `regexBackward4PowerUser` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `bookmarkLine` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `purge` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `incrementalMatchCase` | `yes`/`no`, else kept | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `incrementalHighlightAll` | `yes`/`no`, else kept | `no` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| FindHistory | `incrementalCount` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | kept, no effect yet: the Find window keeps no history across launches |
| History | `nbMaxFile` | clamped 0–30 | `10` | `Parameters.cpp:3757` | `:5532` | applied: File > Recent Files, its length, submenu and labels (FILE-RECENT-1) |
| History | `inSubMenu` | `yes`/`no`, else no | `no` | `Parameters.cpp:3757` | `:5532` | applied: File > Recent Files, its length, submenu and labels (FILE-RECENT-1) |
| History | `customLength` | see CFG-READ | `-1` | `Parameters.cpp:3757` | `:5532` | applied: File > Recent Files, its length, submenu and labels (FILE-RECENT-1) |
<!-- fields:end -->

## Fixtures and tests

- `crates/npp_core/tests/fixtures/config/v899-layout.xml`: v8.9.9 ships no `config.model.xml`, so
  the fixture is the layout comment above each writer block, copied verbatim, with
  `ColorPickerCustomColors`, `FindHistory`, `History`, `ProjectPanels` and `DockingManager` in
  their writers' layouts. A `config.xml` captured from the reference build
  ([14-conformance.md](../14-conformance.md)) is still to come.
- `crates/npp_core/tests/config.rs`: the fixture reads as documented and round-trips
  (CFG-FIX-1); every row is written and read back (CFG-ROW-1); unknowns survive (CFG-WRITE-2);
  the reader's rules (CFG-READ-*); bounds (CFG-BOUND-1); and a round-trip property over 300
  generated files with valid, invalid, absent and repeated values (CFG-PROP-1).
