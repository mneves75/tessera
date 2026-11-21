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
| `Caret width` | `cursor_shape`: 0–3 `bar`, 4 and 5 `block`; Zed's bar is 2 px at every width, 0 included, and its block is Block After's | `NppBigSwitch.cpp:1981-2000` |
| `Caret blinkRate` | `cursor_blink`: off at 0; any other period is Zed's fixed 500 ms | `NppBigSwitch.cpp:2130-2131` |
| `DarkMode colorTone`, `customColor*` | `theme_overrides` of Tessera Dark: `tab_bar.background`, `panel.background`, `tab.active_background`, `tab.inactive_background`, `status_bar.background`, `text`, `text.muted`, `text.disabled`, `border`, `border.focused`, `border.disabled`, `element.hover`, `ghost_element.hover` (`preferences::dark_chrome`) | `NppDarkMode.cpp:214-418` |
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
- Not applied yet, each kept as read: the fields the table below marks "kept, no effect yet",
  each with its reason; each Preferences control's reason is PREF-CTRL-2.

## Fields (CFG-FIELD-1)

Generated from `npp_core::formats::config::FIELDS` (`config_doc_is_current`;
`TESSERA_UPDATE_CONFIG_DOC=1` rewrites it). Read is the reader branch, Write the writer block.
"Kept, no effect" fields are read and written so the file round-trips; "applied" names what the
field changes in Tessera.

<!-- fields:begin -->
| Entry | Field | Rule | Default | Read | Write | Tessera |
|---|---|---|---|---|---|---|
| ToolBar | `visible` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6061` | `:7670` | applied: `no` hides Notepad++'s toolbar along the top of the window, under the menu bar (VIEW-TOOLBAR-1, `Parameters.cpp:6063`, `Notepad_plus.cpp:785`, `:799`; `the_toolbar_follows_config_xml`) |
| ToolBar | `fluentColor` | 0–9, else kept | `0` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: `fluentColor`, `fluentCustomColor` and `fluentMono` recolour Notepad++'s own Fluent icon images, and Notepad++ itself replaces them at launch with `DarkMode`'s fields for its mode (`Notepad_plus.cpp:783`, `NppDarkMode.cpp:582-596`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours (VIEW-TOOLBAR-1) |
| ToolBar | `fluentCustomColor` | int | `0` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: `fluentColor`, `fluentCustomColor` and `fluentMono` recolour Notepad++'s own Fluent icon images, and Notepad++ itself replaces them at launch with `DarkMode`'s fields for its mode (`Notepad_plus.cpp:783`, `NppDarkMode.cpp:582-596`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours (VIEW-TOOLBAR-1) |
| ToolBar | `fluentMono` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6061` | `:7670` | kept, no effect on macOS: `fluentColor`, `fluentCustomColor` and `fluentMono` recolour Notepad++'s own Fluent icon images, and Notepad++ itself replaces them at launch with `DarkMode`'s fields for its mode (`Notepad_plus.cpp:783`, `NppDarkMode.cpp:582-596`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours (VIEW-TOOLBAR-1) |
| ToolBar | (text) | one of `small` `large` `small2` `large2` `standard`, else `standard` | `standard` | `Parameters.cpp:6061` | `:7670` | kept, no effect: Notepad++ draws the icon set of `DarkMode`'s `lightToolBarIconSet` or `darkToolBarIconSet` for its mode and only writes it here at exit (`Notepad_plus.cpp:783-784`, `Parameters.cpp:7670-7715`), so Tessera reads those fields and writes this one as read (VIEW-TOOLBAR-1) |
| StatusBar | (text) | `show`/`hide`, else kept | `show` | `Parameters.cpp:6097` | `:7720` | applied: Zed's `status_bar.show`, hidden too while a window is in Post-It (test `tab_and_status_bar_fields_set_zeds_settings`) |
| TabBar | `dragAndDrop` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | applied: `no` stops a tab being dragged (VIEW-TABBAR-1, `TabBar.cpp:883-888`; `the_tab_bar_follows_config_xml`) |
| TabBar | `drawTopBar` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | applied: the active tab's top bar, the focused or unfocused indicator (VIEW-TABBAR-1, `TabBar.cpp:1545-1572`; `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`) |
| TabBar | `drawInactiveTab` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | applied: inactive tabs take *Inactive tabs*' background, else the active tab's (VIEW-TABBAR-1, `TabBar.cpp:1575-1590`; `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`) |
| TabBar | `reduce` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | applied: `no` draws taller tabs, 25 to 22 (VIEW-TABBAR-1, `Notepad_plus.cpp:466`; `the_tab_bar_follows_config_xml`) |
| TabBar | `closeButton` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | applied: `no` is Zed's `show_close_button` `hidden` (test `tab_and_status_bar_fields_set_zeds_settings`) |
| TabBar | `pinButton` | `yes`/`no`, else kept; all or none | `yes` | `Parameters.cpp:6115` | `:7729` | applied: every tab has a pin button beside its close button (VIEW-TABBAR-1, `TabBar.cpp:1632-1700`; `the_tab_bar_follows_config_xml`) |
| TabBar | `showOnlyPinnedButton` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | applied: only pinned tabs have a pin button (VIEW-TABBAR-1, `TabBar.cpp:1679-1683`; `the_tab_bar_follows_config_xml`) |
| TabBar | `buttonsOninactiveTabs` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | applied: `yes` shows the close button on every tab (`always`), `no` on the active and the hovered tab (`TabBar.cpp:520-570`; test `tab_and_status_bar_fields_set_zeds_settings`) |
| TabBar | `doubleClick2Close` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | applied: a double click on a tab closes it through fileClose, asking Notepad++'s save question for an unsaved document (VIEW-TABBAR-1, `TabBar.cpp:1215-1229`, `NppIO.cpp:1139-1185`; `the_tab_bar_follows_config_xml`, `a_double_click_on_a_dirty_tab_asks_before_closing_it`) |
| TabBar | `vertical` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: Notepad++ stands the tab strip beside the document with its labels turned 90 degrees (`TCS_VERTICAL`, `TabBar.cpp:58`, `lfEscapement = 900` at `:407`); GPUI draws no turned text, and the vendored pane would have to lay its tab bar beside the item, a change to `Pane::render` beyond the tab bar (VIEW-TABBAR-1) |
| TabBar | `multiLine` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | kept, no effect yet: `TCS_MULTILINE` (`TabBar.cpp:64`) wraps the tabs into rows; Zed's `ui::TabBar` is one tab high with a row that scrolls sideways (`tab_bar.rs:100`, `:133`), and the pane's pinned row, end drop target and scroll to the active tab assume that one row (`Pane::render_tab_bar`), so wrapping changes the ui component and the pane's scrolling and drop logic (VIEW-TABBAR-1) |
| TabBar | `hide` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | applied: Zed's `tab_bar.show` (`Notepad_plus_Window.cpp:165-172`; test `tab_and_status_bar_fields_set_zeds_settings`) |
| TabBar | `quitOnEmpty` | `yes`/`no`, else kept; all or none | `no` | `Parameters.cpp:6115` | `:7729` | applied: closing a window's last document sends File > Exit through the quit sequence in the last window and closes any other window, each window being an instance (VIEW-TABBAR-1, `NppIO.cpp:957-964`; `closing_the_last_document_quits_when_config_says`, `closing_the_last_document_of_one_of_two_windows_closes_that_window`) |
| TabBar | `tabCompactLabelLen` | clamped 0–257 | `0` | `Parameters.cpp:6115` | `:7729` | applied: a longer file name shows its first characters and `...` (VIEW-TABBAR-1, `Buffer.cpp:294-305`; `the_tab_bar_follows_config_xml`, `a_long_name_is_compacted`) |
| ScintillaViewsSplitter | (text) | one of `vertical` `horizontal` | `vertical` | `Parameters.cpp:6354` | `:7751` | applied: Move and Clone open the sub view beside the main view (`vertical`) or below it (`horizontal`); Zed's split cannot be rotated, so the value is written back as read (test `the_sub_view_opens_where_the_splitter_says`) |
| UserDefineDlg | `position` | `docked`/`undocked`, else kept; all or none | `docked` | `Parameters.cpp:6370` | `:7758` | kept, no effect on macOS: the UDL editor is a window, not a docked panel |
| UserDefineDlg | (text) | `show`/`hide`, else kept; all or none | `hide` | `Parameters.cpp:6370` | `:7758` | kept, no effect on macOS: the UDL editor is a window, not a docked panel |
| TabSetting | `replaceBySpace` | `yes`/`no`, else no | `no` | `Parameters.cpp:6426` | `:7766` | applied: Zed's `hard_tabs` is its opposite, where langs.xml sets no `tabSettings` |
| TabSetting | `size` | see CFG-READ | `4` | `Parameters.cpp:6426` | `:7766` | applied: Zed's `tab_size`, where langs.xml sets no `tabSettings` (`ScintillaEditView.cpp:4436-4451`) |
| TabSetting | `backspaceUnindent` | `yes`/`no`, else no | `no` | `Parameters.cpp:6426` | `:7766` | applied: off, Backspace in leading spaces deletes one space; on, it goes back to the tab stop; a langs.xml language with `tabSettings` uses its own (EDIT-BKSP-1, test `backspace_in_indentation_follows_config_xml`) |
| AppPosition | `x` | `stoi`, all or none | `0` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `y` | `stoi`, all or none | `0` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `width` | `stoi`, all or none | `1024` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `height` | `stoi`, all or none | `700` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| AppPosition | `isMaximized` | `yes`/`no`, else no | `no` | `Parameters.cpp:6442` | `:7775` | kept, no effect on macOS: Zed restores window bounds itself |
| FindWindowPosition | `left` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | applied: the Find window opens at the saved left, top and width when the height is not 0, else centred, kept on a screen, and in less mode; the exit write saves its frame in macOS points and the mode (SRCH-MAC-1; `find_window::tests::the_window_opens_where_it_was_and_in_its_mode`, `find_window::tests::a_zero_height_position_opens_centred`) |
| FindWindowPosition | `top` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | applied: the Find window opens at the saved left, top and width when the height is not 0, else centred, kept on a screen, and in less mode; the exit write saves its frame in macOS points and the mode (SRCH-MAC-1; `find_window::tests::the_window_opens_where_it_was_and_in_its_mode`, `find_window::tests::a_zero_height_position_opens_centred`) |
| FindWindowPosition | `right` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | applied: the Find window opens at the saved left, top and width when the height is not 0, else centred, kept on a screen, and in less mode; the exit write saves its frame in macOS points and the mode (SRCH-MAC-1; `find_window::tests::the_window_opens_where_it_was_and_in_its_mode`, `find_window::tests::a_zero_height_position_opens_centred`) |
| FindWindowPosition | `bottom` | `stoi`, all or none | `0` | `Parameters.cpp:6473` | `:7786` | applied: the Find window opens at the saved left, top and width when the height is not 0, else centred, kept on a screen, and in less mode; the exit write saves its frame in macOS points and the mode (SRCH-MAC-1; `find_window::tests::the_window_opens_where_it_was_and_in_its_mode`, `find_window::tests::a_zero_height_position_opens_centred`) |
| FindWindowPosition | `isLessModeOn` | `yes`/`no`, else no | `no` | `Parameters.cpp:6473` | `:7786` | applied: the Find window opens at the saved left, top and width when the height is not 0, else centred, kept on a screen, and in less mode; the exit write saves its frame in macOS points and the mode (SRCH-MAC-1; `find_window::tests::the_window_opens_where_it_was_and_in_its_mode`, `find_window::tests::a_zero_height_position_opens_centred`) |
| FinderConfig | `wrappedLines` | `yes`/`no`, else no | `no` | `Parameters.cpp:6506` | `:7797` | applied: the results panel starts wrapped and purging from it and its menu writes them, the one-entry rule is read at each search, and Find and Replace in Files read open files from disk with `FiF_ignoreunsavedChangesInOpenedFiles` (SRCH-FINDER-1; `results::tests::finder_config_applies_and_is_written`, `find_in_files::tests::ignoring_unsaved_changes_reads_open_files_from_disk`) |
| FinderConfig | `purgeBeforeEverySearch` | `yes`/`no`, else no | `no` | `Parameters.cpp:6506` | `:7797` | applied: the results panel starts wrapped and purging from it and its menu writes them, the one-entry rule is read at each search, and Find and Replace in Files read open files from disk with `FiF_ignoreunsavedChangesInOpenedFiles` (SRCH-FINDER-1; `results::tests::finder_config_applies_and_is_written`, `find_in_files::tests::ignoring_unsaved_changes_reads_open_files_from_disk`) |
| FinderConfig | `showOnlyOneEntryPerFoundLine` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6506` | `:7797` | applied: the results panel starts wrapped and purging from it and its menu writes them, the one-entry rule is read at each search, and Find and Replace in Files read open files from disk with `FiF_ignoreunsavedChangesInOpenedFiles` (SRCH-FINDER-1; `results::tests::finder_config_applies_and_is_written`, `find_in_files::tests::ignoring_unsaved_changes_reads_open_files_from_disk`) |
| FinderConfig | `FiF_ignoreunsavedChangesInOpenedFiles` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6506` | `:7797` | applied: the results panel starts wrapped and purging from it and its menu writes them, the one-entry rule is read at each search, and Find and Replace in Files read open files from disk with `FiF_ignoreunsavedChangesInOpenedFiles` (SRCH-FINDER-1; `results::tests::finder_config_applies_and_is_written`, `find_in_files::tests::ignoring_unsaved_changes_reads_open_files_from_disk`) |
| noUpdate | (text) | see CFG-READ | `no` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| noUpdate | `intervalDays` | int | `15` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| noUpdate | `nextUpdateDate` | string | `20080426` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| noUpdate | `autoUpdateMode` | see CFG-READ | `1` | `Parameters.cpp:6845` | `:7806` | kept, never acted on: Tessera has no updater and reaches no network (00-overview) |
| Auto-detection | (text) | one of `yesOld` `autoOld` `Update2EndOld` `autoUpdate2EndOld` `yes` `auto` `Update2End` `autoUpdate2End`, else `no` | `yes` | `Parameters.cpp:6170` | `:7860` | applied: window and tab activation check the files it names and ask, reload or go to the end by its value (VIEW-EXT-1, `Parameters.cpp:6169-6196`; `every_auto_detection_value`, `documents::external_change::tests`) |
| CheckHistoryFiles | (text) | `yes`/`no`, else no | `no` | `Parameters.cpp:6349` | `:7866` | applied: `yes` drops a recent file that is gone at launch (FILE-RECENT-1, `Notepad_plus.cpp:684-691`) |
| TrayIcon | (text) | one of `no` `0` `yes` `1` `2` `3`, else `0` | `0` | `Parameters.cpp:6200` | `:7872` | kept, no effect on macOS: no tray (windows-mapping) |
| MaintainIndent | (text) | one of `yes` `no` `0` `1` `2`, else `1` | `1` | `Parameters.cpp:6242` | `:7880` | applied: Zed's `auto_indent`, 0 `none`, 1 `preserve_indent`, 2 `syntax_aware` (`Notepad_plus.cpp:3837-3886`) |
| TagsMatchHighLight | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6290` | `:7886` | applied: the tag at the caret and its match light in XML, HTML, PHP, ASP and JSP, and with `TagAttrHighLight` its attributes (EDIT-TAG-1, `matching::tests::the_tag_at_the_caret_lights_with_its_match`) |
| TagsMatchHighLight | `TagAttrHighLight` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6290` | `:7886` | applied: the tag at the caret and its match light in XML, HTML, PHP, ASP and JSP, and with `TagAttrHighLight` its attributes (EDIT-TAG-1, `matching::tests::the_tag_at_the_caret_lights_with_its_match`) |
| TagsMatchHighLight | `HighLightNonHtmlZone` | `yes`/`no`, else no | `no` | `Parameters.cpp:6290` | `:7886` | kept, no effect in Notepad++ either: 8.9.9 reads and writes it (`Parameters.cpp:6297`, `:7888`) and nothing uses it |
| RememberLastSession | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6222` | `:7893` | applied: quit writes `session.xml` and launch restores it (VIEW-QUIT-1, VIEW-LAUNCH-1) |
| KeepSessionAbsentFileEntries | (text) | `yes`/`no`, else no | `no` | `Parameters.cpp:6227` | `:7898` | applied: `yes` asks once per session load and keeps each missing file as an empty read-only placeholder the session writes back (VIEW-LAUNCH-2, `missing_session_files_become_placeholders_when_kept`) |
| DetectEncoding | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6232` | `:7903` | applied: `no` turns uchardet off for a document's load (ENC-LOAD-3, `Buffer.cpp:2258-2262`; `detect_encoding_no_skips_uchardet`) |
| SaveAllConfirm | (text) | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6237` | `:7908` | applied: Save All of more than the active document asks first; "Always yes" turns it off (FILE-SAVEALL-1, test `save_all_asks_first`) |
| NewDocDefaultSettings | `format` | see CFG-READ | `2` | `Parameters.cpp:6515` | `:7914` | applied: a new document's EOL (`Buffer.cpp:110`, ENC-EOL-1); 2 when absent (CFG-DEV-5) |
| NewDocDefaultSettings | `encoding` | see CFG-READ | `4` | `Parameters.cpp:6515` | `:7914` | applied: a new document's encoding (`Buffer.cpp:111`) |
| NewDocDefaultSettings | `lang` | int, absent 0 | `0` | `Parameters.cpp:6515` | `:7914` | applied: a new document's language, by `LangType` index; the user language with no `udl` is Normal Text (CFG-APPLY-1, `Buffer.cpp:1812-1849`; `new_documents_take_the_preferred_language_and_code_page`) |
| NewDocDefaultSettings | `udl` | string, absent `` | "" | `Parameters.cpp:6515` | `:7914` | applied: the user-defined language a new document takes when `lang` is the user language; one no longer installed is Normal Text (CFG-APPLY-1, `Buffer.cpp:1816-1847`; `new_documents_take_the_preferred_language_and_code_page`) |
| NewDocDefaultSettings | `codepage` | int | `-1` | `Parameters.cpp:6515` | `:7914` | applied: a code page other than -1 makes a new document ANSI in it (CFG-APPLY-1, `Buffer.cpp:111-113`; `new_documents_take_the_preferred_language_and_code_page`) |
| NewDocDefaultSettings | `openAnsiAsUTF8` | see CFG-READ | `no` | `Parameters.cpp:6515` | `:7914` | applied: each attribute's row says how (CFG-APPLY-1) |
| NewDocDefaultSettings | `addNewDocumentOnStartup` | `yes`/`no`, else no | `no` | `Parameters.cpp:6515` | `:7914` | applied: with `RememberLastSession`, a new document opens in front after the session at launch (CFG-APPLY-1, `Notepad_plus_Window.cpp:349-352`; `a_new_document_opens_after_the_session_when_asked`) |
| NewDocDefaultSettings | `useContentAsTabName` | `yes`/`no`, else no | `no` | `Parameters.cpp:6515` | `:7914` | applied: an untitled tab File > Rename did not name takes its first line as its name (CFG-APPLY-1, `NppIO.cpp:2213-2262`; `an_untitled_tab_takes_its_first_line_as_its_name`) |
| langsExcluded | `gr0` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr1` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr2` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr3` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr4` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr5` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr6` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr7` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr8` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr9` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr10` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr11` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `gr12` | see CFG-READ | `0` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| langsExcluded | `langMenuCompact` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6577` | `:7928` | applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`) |
| Print | `lineNumber` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6717` | `:7938` | applied: line numbers print while the line-number margin shows and this is `yes` (FILE-PRINT-1, `print_options_come_from_config_xml`) |
| Print | `formFeedPageBreak` | `yes`/`no`, else kept | `no` | `Parameters.cpp:6717` | `:7938` | applied: a form feed ends its printed page (FILE-PRINT-1, `print_options_come_from_config_xml`) |
| Print | `printOption` | 0–3, else kept | `3` | `Parameters.cpp:6717` | `:7938` | applied: the printed colours: screen, inverted light, black on white or colour on white (FILE-PRINT-1, `printed_colours_are_the_documents_styles`) |
| Print | `headerLeft` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `headerMiddle` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `headerRight` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `footerLeft` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `footerMiddle` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `footerRight` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed page's header and footer (FILE-PRINT-2) |
| Print | `headerFontName` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed header's font, Arial when empty (FILE-PRINT-2, `print_options_come_from_config_xml`) |
| Print | `headerFontStyle` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed header's bold and italic bits (FILE-PRINT-2, `print_options_come_from_config_xml`) |
| Print | `headerFontSize` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed header's size, 9 points when 0 (FILE-PRINT-2, `print_options_come_from_config_xml`) |
| Print | `footerFontName` | string, absent `` | "" | `Parameters.cpp:6717` | `:7938` | applied: the printed footer's font, Arial when empty (FILE-PRINT-2, `print_options_come_from_config_xml`) |
| Print | `footerFontStyle` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed footer's bold and italic bits (FILE-PRINT-2, `print_options_come_from_config_xml`) |
| Print | `footerFontSize` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed footer's size, 9 points when 0 (FILE-PRINT-2, `print_options_come_from_config_xml`) |
| Print | `margeLeft` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed page's left margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`) |
| Print | `margeRight` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed page's right margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`) |
| Print | `margeTop` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed page's top margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`) |
| Print | `margeBottom` | int, absent 0 | `0` | `Parameters.cpp:6717` | `:7938` | applied: the printed page's bottom margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`) |
| Backup | `action` | 0–2, else kept | `0` | `Parameters.cpp:6751` | `:7945` | applied: `action` 1 copies the file a Save replaces to `<name>.bak` beside it, 2 to `nppBackup/<name>.<time>.bak`, into `dir` when `useCustumDir` (FILE-BACKUP-1, `NppIO.cpp:1794-1877`; `names_and_folders`, `a_save_backs_up_the_file_it_replaces`, `a_failed_backup_asks_before_saving`) |
| Backup | `useCustumDir` | `yes`/`no`, else no | `no` | `Parameters.cpp:6751` | `:7945` | applied: `action` 1 copies the file a Save replaces to `<name>.bak` beside it, 2 to `nppBackup/<name>.<time>.bak`, into `dir` when `useCustumDir` (FILE-BACKUP-1, `NppIO.cpp:1794-1877`; `names_and_folders`, `a_save_backs_up_the_file_it_replaces`, `a_failed_backup_asks_before_saving`) |
| Backup | `dir` | string, absent `` | "" | `Parameters.cpp:6751` | `:7945` | applied: `action` 1 copies the file a Save replaces to `<name>.bak` beside it, 2 to `nppBackup/<name>.<time>.bak`, into `dir` when `useCustumDir` (FILE-BACKUP-1, `NppIO.cpp:1794-1877`; `names_and_folders`, `a_save_backs_up_the_file_it_replaces`, `a_failed_backup_asks_before_saving`) |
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
| auto-completion | `insertSelectedItemUseENTER` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | applied: off, Enter on the list types a new line (EDIT-AC-1, test `list_keys_and_hints_follow_config_xml`) |
| auto-completion | `insertSelectedItemUseTAB` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | applied: off, Tab on the list types a tab (EDIT-AC-1, test `list_keys_and_hints_follow_config_xml`) |
| auto-completion | `autoCBrief` | `yes`/`no`, else no | `no` | `Parameters.cpp:6783` | `:7996` | applied: with `autoCAction` 1, `yes` lists the API's brief form (`preferences::tests::auto_c_brief_lists_the_brief_api`) |
| auto-completion | `funcParams` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6783` | `:7996` | applied: off, typing shows no call tip (EDIT-AC-1, test `list_keys_and_hints_follow_config_xml`) |
| auto-insert | `parentheses` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`) |
| auto-insert | `brackets` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`) |
| auto-insert | `curlyBrackets` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`) |
| auto-insert | `quotes` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`) |
| auto-insert | `doubleQuotes` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`) |
| auto-insert | `htmlXmlTag` | `yes`/`no`, else no | `no` | `Parameters.cpp:6802` | `:8010` | applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`) |
| sessionExt | (text) | text | "" | `Parameters.cpp:6823` | `:8031` | applied: a file with this extension, however opened, loads as a session and is skipped inside one (FILE-OPEN-EXT-1, `a_session_extension_file_loads_as_a_session`) |
| workspaceExt | (text) | text | "" | `Parameters.cpp:6834` | `:8038` | applied: a file with this extension, however opened, opens in Project Panel 1 and is skipped inside a session (FILE-OPEN-EXT-1, `a_workspace_extension_file_opens_in_project_panel_1`) |
| MenuBar | (text) | `show`/`hide`, else kept | `show` | `Parameters.cpp:6102` | `:8045` | kept, no effect on macOS: the menu bar is the system's |
| DialogFont | `size` | 16-bit unsigned | `8` | `Parameters.cpp:6107` | `:8052` | kept, no effect on macOS: dialogs use the system font |
| DialogFont | `fontName` | string, absent `MS Shell Dlg` | `MS Shell Dlg` | `Parameters.cpp:6107` | `:8052` | kept, no effect on macOS: dialogs use the system font |
| Caret | `width` | int | `1` | `Parameters.cpp:6436` | `:8060` | applied: 0–3 Zed's `cursor_shape` `bar`, 4 (Block) and 5 (Block After) `block` (`NppBigSwitch.cpp:1981-2000`, test `each_field_maps_to_its_zed_setting`). Deviation, since Zed v1.28.1 has no setting for it (`assets/settings/default.json:295-307` offers only `cursor_blink` and `cursor_shape`): Zed's bar is 2 px whatever the width (`editor/src/element.rs:11083`), so 0, which hides Scintilla's caret (`ViewStyle::IsCaretVisible`, `ViewStyle.cxx:739-743`), and 1–3 all show it; Zed's block sits after a forward selection, as Block After does, where Block draws inside it (`DrawCaretInsideSelection`, `ViewStyle.cxx:745-751`) |
| Caret | `blinkRate` | int | `600` | `Parameters.cpp:6436` | `:8060` | applied: 0 turns Zed's `cursor_blink` off (`SCI_SETCARETPERIOD`, `NppBigSwitch.cpp:2130-2131`, test `each_field_maps_to_its_zed_setting`). Deviation, since Zed v1.28.1 has no setting for it: any other period blinks at Zed's fixed 500 ms (`CURSOR_BLINK_INTERVAL`, `editor/src/editor.rs:305`) |
| openSaveDir | `value` | 0–2, else kept | `0` | `Parameters.cpp:6871` | `:8068` | applied: 0 the active document's folder, 1 the last used folder, 2 `defaultDirPath` (FILE-DIR-1, `Notepad_plus.cpp:7345-7358`; `panels_start_in_the_open_save_dir_folder`) |
| openSaveDir | `defaultDirPath` | string, if not empty | "" | `Parameters.cpp:6871` | `:8068` | applied: with `value` 2, the panels' folder, `%NAME%` expanded, while it exists (FILE-DIR-1, `Parameters.cpp:3184-3196`; `panels_start_in_the_open_save_dir_folder`) |
| openSaveDir | `lastUsedDirPath` | string, if not empty | "" | `Parameters.cpp:6871` | `:8068` | applied: with `value` 1, the panels' folder, set to the folder each panel returns in (FILE-DIR-1, `CustomFileDialog.cpp:875-881`; `panels_start_in_the_open_save_dir_folder`) |
| titleBar | `short` | `yes`/`no`, else no | `no` | `Parameters.cpp:6890` | `:8077` | applied: `short` shows the active document's file name in the window title, else its full path, after `*` while unsaved (VIEW-TITLE-1, `Notepad_plus.cpp:4360-4394`; `the_title_follows_title_bar_short`) |
| insertDateTime | `customizedFormat` | string, absent `` | `yyyy-MM-dd HH:mm:ss` | `Parameters.cpp:6895` | `:8084` | applied: Edit > Insert > Date Time (customized) (EDIT-DATE-1) |
| insertDateTime | `reverseDefaultOrder` | `yes`/`no`, else no | `no` | `Parameters.cpp:6895` | `:8084` | applied: Date Time (short/long) puts the date first (EDIT-DATE-2, test `insert_date_time_follows_reverse_default_order`) |
| wordCharList | `useDefault` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6901` | `:8092` | applied: the word keys, double-click and word commands (EDIT-WORD-1) |
| wordCharList | `charsAdded` | string, absent `` | "" | `Parameters.cpp:6901` | `:8092` | applied: the word keys, double-click and word commands (EDIT-WORD-1) |
| delimiterSelection | `leftmostDelimiter` | see CFG-READ | `40` | `Parameters.cpp:6907` | `:8100` | applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1) |
| delimiterSelection | `rightmostDelimiter` | see CFG-READ | `41` | `Parameters.cpp:6907` | `:8100` | applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1) |
| delimiterSelection | `delimiterSelectionOnEntireDocument` | `yes`/`no`, else no | `no` | `Parameters.cpp:6907` | `:8100` | applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1) |
| largeFileRestriction | `fileSizeMB` | 1–4096, else kept | `200` | `Parameters.cpp:6921` | `:8110` | applied: a file of `fileSizeMB` or more opens in large-file mode when `isEnabled`: no styling, no snapshot, no backup on save, no language from its content, word wrap off with `deactivateWordWrap`; past 2 GB it asks first unless `suppress2GBWarning` (VIEW-LARGE-1; `a_large_file_turns_its_features_off`, `a_2gb_file_asks_first`) |
| largeFileRestriction | `isEnabled` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6921` | `:8110` | applied: a file of `fileSizeMB` or more opens in large-file mode when `isEnabled`: no styling, no snapshot, no backup on save, no language from its content, word wrap off with `deactivateWordWrap`; past 2 GB it asks first unless `suppress2GBWarning` (VIEW-LARGE-1; `a_large_file_turns_its_features_off`, `a_2gb_file_asks_first`) |
| largeFileRestriction | `allowAutoCompletion` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | applied: in a large document, typing neither auto-inserts, opens the list nor shows a call tip unless `yes` (VIEW-LARGE-1, `NppNotification.cpp:213`; `a_large_document_completes_nothing_while_typing`) |
| largeFileRestriction | `allowBraceMatch` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | applied: in a large document, brace matching lights nothing unless `yes` (VIEW-LARGE-1, `Notepad_plus.cpp:3222`; `a_large_document_lights_no_brace`) |
| largeFileRestriction | `allowSmartHilite` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | applied: in a large document, smart highlighting lights nothing unless `yes` (VIEW-LARGE-1, `NppNotification.cpp:458,477`; `a_large_document_lights_no_occurrence`) |
| largeFileRestriction | `allowClickableLink` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | applied: in a large document, links are neither underlined nor opened by a double click unless `yes` (VIEW-LARGE-1, `Notepad_plus.cpp:3722`; `a_large_document_has_no_clickable_link`) |
| largeFileRestriction | `deactivateWordWrap` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6921` | `:8110` | applied: a file of `fileSizeMB` or more opens in large-file mode when `isEnabled`: no styling, no snapshot, no backup on save, no language from its content, word wrap off with `deactivateWordWrap`; past 2 GB it asks first unless `suppress2GBWarning` (VIEW-LARGE-1; `a_large_file_turns_its_features_off`, `a_2gb_file_asks_first`) |
| largeFileRestriction | `suppress2GBWarning` | `yes`/`no`, else no | `no` | `Parameters.cpp:6921` | `:8110` | applied: a file of `fileSizeMB` or more opens in large-file mode when `isEnabled`: no styling, no snapshot, no backup on save, no language from its content, word wrap off with `deactivateWordWrap`; past 2 GB it asks first unless `suppress2GBWarning` (VIEW-LARGE-1; `a_large_file_turns_its_features_off`, `a_2gb_file_asks_first`) |
| multiInst | `setting` | 0–2, else kept | `0` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| multiInst | `clipboardHistory` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, Clipboard History reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`) |
| multiInst | `documentList` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, the Document List reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`) |
| multiInst | `characterPanel` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, the Character Panel reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`) |
| multiInst | `folderAsWorkspace` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, Folder as Workspace reopens at launch only when `yes` (FAW-CONFIG-2) |
| multiInst | `projectPanels` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, Projects 1-3 reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`) |
| multiInst | `documentMap` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, the Document Map reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`) |
| multiInst | `fuctionList` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | applied: under `-nosession`, the Function List reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`) |
| multiInst | `pluginPanels` | `yes`/`no`, else no | `no` | `Parameters.cpp:6948` | `:8125` | kept, no effect on macOS: one instance, as a macOS app |
| MISC | `fileSwitcherWithoutExtColumn` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: `yes` hides the Document List's Ext. column (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`) |
| MISC | `fileSwitcherExtWidth` | int | `50` | `Parameters.cpp:7002` | `:8143` | applied: the Document List's Ext. column width in points (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`) |
| MISC | `fileSwitcherWithoutPathColumn` | `yes`/`no`, else no | `yes` | `Parameters.cpp:7002` | `:8143` | applied: `no` shows the Document List's Path column (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`) |
| MISC | `fileSwitcherPathWidth` | int | `50` | `Parameters.cpp:7002` | `:8143` | applied: the Document List's Path column width in points (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`) |
| MISC | `fileSwitcherNoGroups` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: `yes` lists the Document List flat, the active view first; else the main view's group leads (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`) |
| MISC | `backSlashIsEscapeCharacterForSql` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7002` | `:8143` | applied: the SQL lexer's `sql.backslash.escapes`, every open document restyled (LEX-SQL-1, `highlight::tests::the_sql_backslash_option_restyles_open_documents`) |
| MISC | `writeTechnologyEngine` | 0–5, else kept | `1` | `Parameters.cpp:7002` | `:8143` | kept, no effect on macOS: picks GDI or a DirectWrite mode for Scintilla's drawing (`SCI_SETTECHNOLOGY`, `ScintillaEditView.cpp:480-500`), Windows' text renderers; Zed draws text with Core Text and Metal |
| MISC | `isFolderDroppedOpenFiles` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: a dropped folder opens its files when `yes` (`folder_workspace::tests::a_drop_is_files_folders_or_refused`) |
| MISC | `docPeekOnTab` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: hovering a tab whose document no view shows peeks at it (VIEW-PEEK-1, `NppNotification.cpp:684-716`; `a_hovered_tab_peeks_at_its_document`) |
| MISC | `docPeekOnMap` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect yet: hovering a tab does not show its document in the Document Map (`NppNotification.cpp:718-760`); the map is the active editor's own minimap of its own buffer (DM-1), which only the vendored editor could point at another document |
| MISC | `sortFunctionList` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: `yes` sorts the Function List of a document it has not shown yet (FL-PANEL-5, `functionListPanel.cpp:317-322`; `sort_function_list_sorts_a_new_document`) |
| MISC | `saveDlgExtFilterToAllTypes` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect on macOS: the state of the Windows Save As dialog's "Append extension" check box (`CustomFileDialog`, `NppIO.cpp:2010`, `:2029`, `:2041`); Tessera's Save As is Zed's path prompt, with no file-type list, so no extension is appended either way |
| MISC | `muteSounds` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: `yes` silences the Find window's Not found beep, Tessera's only sound (`FindReplaceDlg.cpp:4445-4446`; SRCH-MAC-1; `find_window::tests::not_found_beeps_unless_sounds_are_muted`) |
| MISC | `enableFoldCmdToggable` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | applied: Fold and Unfold Current Level each toggle the current level (VIEW-FOLD-1, test `fold_current_level_toggles_when_config_says`) |
| MISC | `hideMenuRightShortcuts` | `yes`/`no`, else no | `no` | `Parameters.cpp:7002` | `:8143` | kept, no effect on macOS: it removes the ＋ ▼ ✕ items Notepad++ puts at the right end of its Win32 menu bar (`Notepad_plus.rc:1366-1371`, `NppBigSwitch.cpp:4438-4459`, at launch `Notepad_plus.cpp:874-878`), not the shortcut text of menu items; the macOS menu bar has no such items (`tools/gen_menu.py` leaves them out), New and Close being in the File menu and the documents in the Window menu |
| MISC | `isFawSymlinkAllowed` | `yes`/`no`, else kept | `no` | `Parameters.cpp:7002` | `:8143` | applied: `no` lists no symbolic link in Folder as Workspace, read when a folder is added (FAW-LINK-1, `fileBrowser.cpp:1009`; `links_are_listed_only_when_allowed`) |
| Searching | `monospacedFontFindDlg` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `fillFindFieldWithSelected` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `fillFindFieldSelectCaret` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `findDlgAlwaysVisible` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `confirmReplaceInAllOpenDocs` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `replaceStopsWithoutFindingNext` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `inSelectionAutocheckThreshold` | 0–1024, else kept | `1024` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `fillFindWhatThreshold` | 1–16383, else kept | `1024` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `fillDirFieldFromActiveDoc` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
| Searching | `incrementalSearchBarAtTop` | `yes`/`no`, else no | `no` | `Parameters.cpp:6975` | `:8168` | applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`) |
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
| DarkMode | `colorTone` | see CFG-READ | `0` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone (0 black, 1–6 red, green, blue, purple, cyan, olive, 32 the `customColor*` fields) colours Tessera's dark Zed theme's tab bar, tabs, status bar, panels, text, borders and hovered and disabled controls, as Notepad++ paints its chrome (`NppDarkMode.cpp:214-418`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorTop` | int, absent 2105376 | `2105376` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: the tab bar's and panels' background, `pureBackground` (`TabBar.cpp:1258`, `DockingCont.cpp:289`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorMenuHotTrack` | int, absent 4539717 | `4539717` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a hovered list item or control, `hotBackground` (`NppDarkMode.cpp:2075`, `:3326`, `:3388`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`); its menu-bar and toolbar hot track has no counterpart, the menu bar being the system's and Tessera's toolbar using Zed's button hover |
| DarkMode | `customColorActive` | int, absent 3684408 | `3684408` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: the active tab's background, `softerBackground` (`TabBar.cpp:1452`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorMain` | int, absent 2105376 | `2105376` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: an inactive tab's and the status bar's background, `background` (`TabBar.cpp:1453`, `StatusBar.cpp:70`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorError` | int, absent 176 | `176` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: `errorBackground` colours only the Shortcut Mapper grid's protected cells (`ShortcutMapper.cpp:188`) and is handed to Win32 plugins (`NPPM_GETDARKMODECOLORS`, `NppBigSwitch.cpp:3780`); Tessera's Shortcut Mapper is a list with no such cells, and Tessera loads no Win32 plugins |
| DarkMode | `customColorText` | int, absent 14737632 | `14737632` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: text, `text` (`TabBar.cpp:1462`, `StatusBar.cpp:125`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorDarkText` | int, absent 12632256 | `12632256` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: muted text such as an inactive tab's, `darkerText` (`TabBar.cpp:1463`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorDisabledText` | int, absent 8421504 | `8421504` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a disabled control's label, `disabledText` (`NppDarkMode.cpp:1180`, `:1481`, `:2099`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorLinkText` | int, absent 65535 | `65535` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: `linkText` colours only a highlighted button-style tab's label (`TCS_BUTTONS`, `NppDarkMode.cpp:1627-1632`) and is handed to Win32 plugins (`NppBigSwitch.cpp:3784`); Tessera has no button-style tab control |
| DarkMode | `customColorEdge` | int, absent 6579300 | `6579300` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: borders, `edge` (`TabBar.cpp:1605`, `StatusBar.cpp:98`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorHotEdge` | int, absent 10197915 | `10197915` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a hot or focused control's frame, `hotEdge` (`NppDarkMode.cpp:1932`, `:2127`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `customColorDisabledEdge` | int, absent 4737096 | `4737096` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a disabled control's frame, `disabledEdge` (`NppDarkMode.cpp:1934`, `:2127`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`) |
| DarkMode | `enableWindowsMode` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | applied: the styles and Zed's mode follow the system's light or dark mode (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`) |
| DarkMode | `darkThemeName` | see CFG-READ | `DarkModeDefault.xml` | `Parameters.cpp:7040` | `:8224` | applied: the dark styles are read from and saved to `themes/` under this name (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`) |
| DarkMode | `darkToolBarIconSet` | 0–4, else kept | `0` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode, the toolbar's icon set: 1 and 3 (the large sets) draw 32-point buttons, 0, 2 and 4 16-point ones, each with Zed's icon or a text label (VIEW-TOOLBAR-1, `NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-596`, `Notepad_plus.cpp:783-784`, `ToolBar.cpp:267`; `the_toolbar_follows_config_xml`, `npp_core::toolbar::tests`); the Find results panel's tab icon it also picks (`FindReplaceDlg.cpp:3876`) has no counterpart, Tessera's panels drawing no tab icons |
| DarkMode | `darkTbFluentColor` | 0–9, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: part of the toolbar's icon look in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons |
| DarkMode | `darkTbFluentCustomColor` | int | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: part of the toolbar's icon look in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons |
| DarkMode | `darkTbFluentMono` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: part of the toolbar's icon look in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons |
| DarkMode | `darkTabIconSet` | 0–2, else kept | `2` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: picks the image list of document status icons (saved, unsaved, read-only, monitored) on the tabs in dark mode (`NppDarkMode::getTabIconSet`, `NppDarkMode.cpp:658-661`; `Notepad_plus.cpp:307-330`, `TAB_ALTICONS`); Tessera's tabs are Zed's, which draw no such icons and show an unsaved document with Zed's dot |
| DarkMode | `darkTabUseTheme` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | applied: in dark mode inactive tabs take *Inactive tabs*' background only when `yes` (VIEW-TABBAR-1, `TabBar.cpp:1459-1464`; `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`) |
| DarkMode | `lightThemeName` | string, absent `` | "" | `Parameters.cpp:7040` | `:8224` | applied: the light styles are read from and saved to `themes/` under this name, `stylers.xml` when empty (STYLE-APPEAR-1, `npp_core::theme::tests::the_dark_mode_fields_choose_the_appearance_and_files`) |
| DarkMode | `lightToolBarIconSet` | 0–4, else kept | `4` | `Parameters.cpp:7040` | `:8224` | applied: in light mode, the toolbar's icon set: 1 and 3 (the large sets) draw 32-point buttons, 0, 2 and 4 16-point ones, each with Zed's icon or a text label (VIEW-TOOLBAR-1, `NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-596`, `Notepad_plus.cpp:783-784`, `ToolBar.cpp:267`; `the_toolbar_follows_config_xml`, `npp_core::toolbar::tests`); the Find results panel's tab icon it also picks (`FindReplaceDlg.cpp:3876`) has no counterpart, Tessera's panels drawing no tab icons |
| DarkMode | `lightTbFluentColor` | 0–9, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: part of the toolbar's icon look in light mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons |
| DarkMode | `lightTbFluentCustomColor` | int | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: part of the toolbar's icon look in light mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons |
| DarkMode | `lightTbFluentMono` | `yes`/`no`, else no | `no` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: part of the toolbar's icon look in light mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons |
| DarkMode | `lightTabIconSet` | 0–2, else kept | `0` | `Parameters.cpp:7040` | `:8224` | kept, no effect on macOS: picks the image list of document status icons (saved, unsaved, read-only, monitored) on the tabs in light mode (`NppDarkMode::getTabIconSet`, `NppDarkMode.cpp:658-661`; `Notepad_plus.cpp:307-330`, `TAB_ALTICONS`); Tessera's tabs are Zed's, which draw no such icons and show an unsaved document with Zed's dot |
| DarkMode | `lightTabUseTheme` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7040` | `:8224` | kept: Notepad++ reads it only in dark mode (`NppDarkMode::useTabTheme`, `NppDarkMode.cpp:663-666`), so it changes nothing there either (VIEW-TABBAR-1) |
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
| ScintillaPrimaryView | `selectedTextForegroundSingleColor` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: selected text takes *Selected text colour*'s foreground, and the Style Configurator enables that well only then (EDIT-SEL-4, `preferences::tests::selected_text_takes_one_colour_when_asked`, `configurator::tests::the_selected_text_foreground_follows_its_preference`) |
| ScintillaPrimaryView | `disableAdvancedScrolling` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | kept, no effect on macOS: `yes` makes the editor keep a mouse-wheel message instead of passing it to the window under the pointer (`ScintillaEditView.cpp:562-576`), a workaround for Windows touchpad drivers (Synaptics); macOS sends each scroll event to the view under the pointer, and Zed scrolls the view it reaches |
| ScintillaPrimaryView | `wrapSymbolShow` | `show`/`hide`, else kept | `hide` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Wrap Symbol, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `Wrap` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | applied: Zed's `soft_wrap`, `editor_width` or `none` (`Notepad_plus.cpp:394-395`) |
| ScintillaPrimaryView | `borderEdge` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | kept, no effect on macOS: it sets the editor window's Win32 frame style, `WS_EX_CLIENTEDGE` (a sunken 3D edge), or `WS_BORDER` in dark mode (`ScintillaEditView::setBorderEdge`, `ScintillaEditView.cpp:4616-4640`; `Notepad_plus.cpp:388-389`); a macOS view has no client edge, and Zed's pane draws none |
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
| ScintillaPrimaryView | `npcNoInputC0` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | kept, no effect on macOS: typing never inserts a C0 character, as `yes` asks (`ScintillaEditView.cpp:678-686`): AppKit sends control keys to commands, not text, and GPUI keeps keys with Control away from the text input (`gpui_macos/src/window.rs:2750-2778`), so `no` has nothing to let through; the value is written back as read |
| ScintillaPrimaryView | `ccShow` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: View > Show Symbol > Show Control Characters & Unicode EOL, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`) |
| ScintillaPrimaryView | `borderWidth` | clamped 0–30 | `2` | `Parameters.cpp:7151` | `:7484` | kept, no effect yet: the gap in pixels between the tab control's frame and the editor, on each side (`DocTabView::reSizeTo`, `DocTabView.cpp:264-285`); Zed v1.28.1 has no setting for a gap around a pane's item (the pane lays the editor out edge to edge, and `assets/settings/default.json` has no such key), so drawing it needs a change to the vendored `workspace` pane |
| ScintillaPrimaryView | `smoothFont` | `yes`/`no`, else no | `no` | `Parameters.cpp:7151` | `:7484` | kept, no effect on macOS: `yes` sets `SCI_SETFONTQUALITY(SC_EFF_QUALITY_LCD_OPTIMIZED)`, Windows' ClearType (`Notepad_plus.cpp:382-386`); macOS has had no subpixel antialiasing since 10.14, and Zed antialiases every font the same way |
| ScintillaPrimaryView | `paddingLeft` | clamped 0–30 | `0` | `Parameters.cpp:7151` | `:7484` | applied: blank pixels between the gutter and the text (EDIT-PAD-1; `view::tests::padding_narrows_the_text`) |
| ScintillaPrimaryView | `paddingRight` | clamped 0–30 | `0` | `Parameters.cpp:7151` | `:7484` | applied: pixels taken from the wrap width (EDIT-PAD-1; `view::tests::padding_narrows_the_text`) |
| ScintillaPrimaryView | `distractionFreeDivPart` | clamped 3–9 | `4` | `Parameters.cpp:7151` | `:7484` | applied: Distraction Free pads each side by 1/n of the width, Zed's `centered_layout` (`preferences::tests::view_fields_map_to_zed`) |
| ScintillaPrimaryView | `lineCopyCutWithoutSelection` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: `no` makes Cut and Copy with nothing selected do nothing (EDIT-LINECOPY-1, test `cut_without_a_selection_follows_config_xml`) |
| ScintillaPrimaryView | `disableSelectedTextDragDrop` | `yes`/`no`, else kept | `no` | `Parameters.cpp:7151` | `:7484` | applied: Zed's selection drag is off (EDIT-SEL-1, `preferences::tests::drag_and_drop_follows_config`) |
| ScintillaPrimaryView | `multiSelection` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:7151` | `:7484` | applied: off, a modifier click places one caret and no command adds a selection, the multi-select ones selecting the word at the caret (EDIT-SEL-2, `preferences::tests::multi_selection_off_keeps_one_caret`, `edit_keys::tests::multi_selection_off_adds_no_caret_from_the_keyboard`) |
| ScintillaPrimaryView | `columnSel2MultiEdit` | see CFG-READ | `yes` | `Parameters.cpp:7151` | `:7484` | applied: off, an arrow, Home or End key leaves a column selection as one caret; on, a caret on each of its lines (EDIT-COLSEL-1, `ScintillaEditView.cpp:797-822`; `commands::column::tests::a_column_selection_becomes_carets_as_config_says`) |
| FindHistory | `nbMaxFindHistoryPath` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `nbMaxFindHistoryFilter` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `nbMaxFindHistoryFind` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `nbMaxFindHistoryReplace` | see CFG-READ | `10` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `matchWord` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `matchCase` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `wrap` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `directionDown` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `fifRecuisive` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `fifInHiddenFolder` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `fifProjectPanel1` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find in Projects tab's Project Panel 1 box, cleared at activation while that panel is hidden (SRCH-FIP-1, `find_in_files::tests::find_in_projects_searches_the_checked_panels`) |
| FindHistory | `fifProjectPanel2` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find in Projects tab's Project Panel 2 box, cleared at activation while that panel is hidden (SRCH-FIP-1, `find_in_files::tests::find_in_projects_searches_the_checked_panels`) |
| FindHistory | `fifProjectPanel3` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find in Projects tab's Project Panel 3 box, cleared at activation while that panel is hidden (SRCH-FIP-1, `find_in_files::tests::find_in_projects_searches_the_checked_panels`) |
| FindHistory | `fifFilterFollowsDoc` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `searchMode` | 0–2, else kept | `0` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `transparencyMode` | 0–2, else kept | `1` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `transparency` | 1–200, else kept | `150` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `dotMatchesNewline` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `isSearch2ButtonsMode` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `regexBackward4PowerUser` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `bookmarkLine` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `purge` | `yes`/`no`, else no | `no` | `Parameters.cpp:3927` | `:8306` | applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`) |
| FindHistory | `incrementalMatchCase` | `yes`/`no`, else kept | `no` | `Parameters.cpp:3927` | `:8306` | applied: the incremental bar's box starts from it each time the bar shows and a click on the box writes it (SRCH-INC-1, `FindReplaceDlg.cpp:6507-6509`, `:6566-6579`; `incremental::tests::the_bar_follows_config_xml`, `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`) |
| FindHistory | `incrementalHighlightAll` | `yes`/`no`, else kept | `no` | `Parameters.cpp:3927` | `:8306` | applied: the incremental bar's box starts from it each time the bar shows and a click on the box writes it (SRCH-INC-1, `FindReplaceDlg.cpp:6507-6509`, `:6566-6579`; `incremental::tests::the_bar_follows_config_xml`, `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`) |
| FindHistory | `incrementalCount` | `yes`/`no`, else kept | `yes` | `Parameters.cpp:3927` | `:8306` | applied: the incremental bar's box starts from it each time the bar shows and a click on the box writes it (SRCH-INC-1, `FindReplaceDlg.cpp:6507-6509`, `:6566-6579`; `incremental::tests::the_bar_follows_config_xml`, `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`) |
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
