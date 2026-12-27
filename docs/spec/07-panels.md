# 07 — Panels

Notepad++ v8.9.9's docked panels on Zed's docks (M6, [the plan](../specs/m6-panels/plan.md)).
Paths are under `PowerEditor/` at tag `v8.9.9`; `fp:` is
`src/WinControls/FunctionList/functionParser.cpp`, `panel:` is `functionListPanel.cpp` beside it.
There is no Windows oracle yet: the fixtures are written from the rules and run on Notepad++'s own
regex wrapper, so every row is "unverified against the reference build" (00-overview). The one
exception is the parse itself, checked against Notepad++'s own expected results (FL-ORACLE-1).

## Function List

Tessera prescans Function List XML for shared depth, attribute and namespace limits before parsing.
A superseded panel request also stops between XML events.

| Id | Behavior | Source | Test |
|---|---|---|---|
| FL-LOAD-1 | `overrideMap.xml` maps a `langID` or a UDL name to a rule file; an entry needs an `id`; `langID` reads as pugixml's `as_int` with −1 when absent; a language without an entry reads its `_langName`.xml; each UDL takes the next slot after `L_EXTERNAL` (97), up to the table's `L_EXTERNAL + nbMaxUserDefined` (122) slots, so 24 UDLs fit | fp:151-180, fp:253-304, `functionParser.h:136`, `:161`, `Notepad_plus_msgs.h:27-44`, `ScintillaEditView.cpp:99-202` | `the_shipped_override_map_names_the_four_udl_parsers`, `an_association_overrides_the_lexer_named_file`, `the_parser_table_ends_after_structured_text_and_24_udls`, `the_parser_table_matches_notepad_plus_plus_headers` |
| FL-LOAD-2 | Without an entry, a language reads `<lexer name>.xml` (`_langNameInfoArray`, `src/ScintillaComponent/ScintillaEditView.cpp:99-200`); `L_JS_EMBEDDED` reads JavaScript's rules; a UDL reads only its entry | fp:151-180, panel:276-277 | same |
| FL-LOAD-3 | The user's `functionList/` folder first, then the installed one (Tessera: the 48 shipped files, embedded unchanged); a file that does not load falls back. Tessera reads the user's file through the settings door (`Root::read`, at most `MAX_FILE_BYTES`, no link), and a refused one falls back too | fp:35-48, :334-338 | `a_rule_file_needs_its_layout_and_an_id`, `a_user_rule_file_too_big_or_linked_falls_back_to_the_shipped_one` |
| FL-LOAD-4 | Rule files load with `parse_cdata \| parse_escapes \| parse_eol` and no `parse_wconv_attribute`: an attribute keeps its line breaks and tabs, which `(?x)` rules with `#` comments need | `src/NppXml.h:89-91` | `attribute_line_breaks_survive_so_free_spacing_comments_end` |
| FL-LOAD-5 | A parser needs `NotepadPlus/functionList/parser` with an `id`; `displayName` defaults to the id; `classRange` and `function` make a mix parser, either alone a zone or unit parser; a zone's functions are named by `functionName/funcNameExpr` | fp:50-149, :188-250 | `a_rule_file_needs_its_layout_and_an_id` |
| FL-RUN-1 | Every search is `SCI_SEARCHINTARGET` with `SCFIND_REGEXP \| SCFIND_POSIX \| SCFIND_REGEXP_DOTMATCHESNL`, no `SCFIND_MATCHCASE` (M3's `npp_regex`, ADR 0013); a pattern Boost refuses finds nothing | fp:397, :476, :540, :591, :636 | `rules_match_without_regard_to_case`, `an_invalid_pattern_finds_nothing` |
| FL-RUN-2 | A match past its range, or ending exactly at its end, stops the loop | fp:407-413, :610-617, :645-652 | `a_match_ending_at_the_documents_end_is_dropped` |
| FL-RUN-3 | Comment zones split the document; the zones between them start one byte after a comment and end one byte before the next | fp:671-697 | `the_byte_after_a_comment_is_outside_every_zone` |
| FL-RUN-4 | Names are a chain of searches, each inside the last match; a name is the text of the last one, cut at 1023 bytes or its first NUL | fp:465-500, `ScintillaEditView.cpp:2733-2738` | `a_name_is_cut_at_1023_bytes` |
| FL-RUN-5 | A class range ends where its open and close symbols balance, skipping symbols inside comments; the mix parser runs the class search again inside each class, then the unit parser in the text no class covers | fp:518-578, :580-628, :722-746 | the fixtures |
| FL-RUN-6 | Tessera's addition, Notepad++ has no limit (Boost bounds each match, not the parse): one parse may search 512 MiB in all (`WORK_BYTES`) and find at most 10,000 entries (`MAX_ENTRIES`, so the panel never lays out more rows); a parse past either shows the root and "Too large to list", never a partial list. The bytes left are checked before each search: a search whose range is longer than what is left, or any search once nothing is left, never runs (a narrower target would change what `$` and lookahead see); one that runs spends the bytes from its start to its match's end or its range's end, at least one, so the bytes also bound how many searches run. Each search's steps are bounded by Boost's fixed state limit (100,000,000 for Scintilla's bidirectional iterator), not by what is left: the wrapper exposes no step count | none (hardening); `boost/regex/v5/perl_matcher_common.hpp:178-182`, `boost/regex/config.hpp:291-292` in M3's vendored wrapper | `a_parse_stops_at_its_budget_and_when_cancelled`, `a_search_past_the_remaining_budget_never_runs` |
| FL-FIX-1 | One fixture per shipped rule file (47): a source written for the rules and the expected tree | `installer/functionList/*.xml` | `every_shipped_rule_file_has_a_fixture_that_matches` |
| FL-ORACLE-1 | Notepad++'s own unit tests (`Test/FunctionList/<lang>[/<case>]`, 46 cases) parsed with the shipped rules (plus `installer/filesForTesting`, as `localUnitestLauncher.ps1:4-6` installs them) and serialized as `FunctionListPanel::serialize` writes them (keys `leaves`, `nodes`, `root`; entries in parse order) must equal `unitTest.expected.result`. The text is the CI's Windows checkout (`core.autocrlf=true`, `CI_build.yml:266-283`), so an LF file is parsed with CR LF line ends. Run with `TESSERA_NPP_ORACLE=<npp clone>`; skipped without it | `Test/FunctionList/unitTest.ps1:21-48`, panel:174-243 | `notepad_plus_plus_function_list_unit_tests` |
| FL-TREE-1 | An entry with a class goes under the root's first node of that exact name (compared through a `MAX_PATH` buffer, so a name over 259 UTF-16 units never matches), made with the entry's position | panel:55-82, `src/WinControls/TreeView/TreeView.cpp:284-305` | `the_tree_groups_by_class_sorts_and_filters` |
| FL-TREE-2 | Unsorted is by position at every level; Sort is by name at every level, ignoring case | panel:123-172, `TreeView.cpp:820-845` | same |
| FL-TREE-3 | The search box shows every leaf whose label contains the text, ignoring case, flat, in the current order | panel:582-628, `TreeView.cpp:713-756` | same, `the_function_list_lists_jumps_sorts_filters_and_hides` |
| FL-TREE-4 | The caret marks the first leaf with the greatest line at or above the caret's | panel:374-436 | `the_caret_marks_the_nearest_entry_above_it` |
| FL-PANEL-1 | View > Function List (`IDM_VIEW_FUNC_LIST`) shows the panel or hides it; showing, switching documents and saving reload it; a leaf's jump (FL-PANEL-4) moves the caret to its position and centers it, unfolding it; a document whose language has no parser shows no root | `src/NppCommands.cpp:1288-1303`, `src/Notepad_plus.cpp:6997-6998`, `src/NppIO.cpp:844-847`, panel:480-505 | `the_function_list_lists_jumps_sorts_filters_and_hides`, `a_language_without_a_parser_shows_no_root` |
| FL-PANEL-3 | A reload cancels the parse still running, copies the document off the UI thread, and greys the previous rows, which refuse selection, focus, click, double click and Enter (and the caret selects none of them) until the new parse lands. Each landed parse raises a generation; a row, a click and the selected row carry the generation they came from, and only the current one acts, so nothing jumps by a range the document no longer has or by an index into the replacement tree; the selection is cleared when a parse lands | Tessera rule (panel:247-346 parses on the UI thread) | `a_row_from_before_a_reparse_never_jumps`, `enter_after_a_reparse_never_jumps_by_index`, `a_stale_row_refuses_the_mouse` |
| FL-PANEL-4 | A click selects a row (the caret's entry is selected too, as `markEntry` selects it) and focuses the list. Up and Down select the adjacent visible row and scroll it into view; either key selects the first row when none is selected. A double click or Enter on a leaf jumps to it | panel:532-534, :543-549; `src/WinControls/TreeView/TreeView.cpp:27-39` | `a_row_jumps_on_double_click_and_enter_not_on_a_click`; live keyboard check |
| FL-PANEL-5 | A document the panel has not shown yet starts sorted when `config.xml`'s `MISC sortFunctionList` is `yes`; one it has shown keeps its own sort (FL-PANEL-2) | `WinControls/FunctionList/functionListPanel.cpp:317-322`, `Parameters.cpp:7022` | `sort_function_list_sorts_a_new_document` |
| FL-PANEL-2 | Search text and Sort are kept per document across switches | panel:89-121, :318-334 | `search_text_and_sort_are_kept_per_document` |
| FL-LANG-1 | A document's language is the first `langs.model.xml` language listing its extension, ignoring ASCII case; otherwise the Zed language the Language menu set | `src/langs.model.xml` | `an_extension_names_its_languages_parser` |

### Deviations

- **Sort order** compares Unicode lowercase, not the Windows locale's `TVM_SORTCHILDREN`.
- **Folding state** of class nodes is not kept: nodes are always expanded (`retrieveFoldingStateTo`,
  `TreeView.cpp:759-818`).
- **Language** follows the extension before a Language menu choice; Notepad++ follows the
  buffer's `LangType`, which the menu changes. Tessera has no per-buffer `LangType` before M4 merges.
- The panel's toolbar has no preferences menu (`panel:348-372`: sort by default and
  `funcListKeepState` belong to M7's `config.xml`).

## Document List

`vfs:` is `src/WinControls/VerticalFileSwitcher/VerticalFileSwitcher.cpp`, `vfslv:` is
`VerticalFileSwitcherListView.cpp` beside it.

| Id | Behavior | Source | Test |
|---|---|---|---|
| DL-ROW-1 | A row's name is the file name without its extension (`PathFindFileName`, `PathRemoveExtension`), its extension keeps the dot (`PathFindExtension`: the last `.` with no space after it; a leading dot starts the extension), its path is the folder with its trailing separator (`_wsplitpath_s` drive and dir); an untitled document has a name only | vfslv:139-170 | `a_row_splits_name_extension_and_folder_as_the_shell_does` |
| DL-ROW-2 | The rows are the active view's tabs in order, then the other view's | `src/Notepad_plus.cpp:6018-6042` | `the_document_list_lists_switches_sorts_closes_and_hides` |
| DL-SORT-1 | A header click on another column sorts it up; on the same column it cycles up, down, and the list's own order; up compares the column's text (`lstrcmp`), down reverses it | vfs:41-56, :434-448, :633-669 | `a_header_click_cycles_up_down_and_the_lists_own_order` |
| DL-PANEL-1 | View > Document List (`IDM_VIEW_DOCLIST`) shows the panel or hides it; the current document's row is selected; a click switches to the document; a middle click closes it, asking about unsaved changes as the tab's Close does | `src/NppCommands.cpp:1146-1166`, vfs:305-333, :362-420, :603-631, `src/NppNotification.cpp:1026-1112` | `the_document_list_lists_switches_sorts_closes_and_hides` |
| DL-PANEL-2 | `config.xml`'s `MISC` options set the columns: `fileSwitcherWithoutExtColumn` (default `no`) and `fileSwitcherWithoutPathColumn` (default `yes`) hide Ext. and Path, `fileSwitcherExtWidth` and `fileSwitcherPathWidth` (50) are their widths in points, Name takes the rest. Unless `fileSwitcherNoGroups` is `yes`, rows group by view, the main view's (the first pane) first and the sub view's under a rule, each sorted on its own; flat, the active view's come first | `WinControls/VerticalFileSwitcher/VerticalFileSwitcherListView.cpp:60-75`, `:99-129`, `:157` | `the_misc_options_set_the_columns_and_groups` |
| DL-ICON-1 | A row starts with its document's icon: monitored, else read-only, else unsaved, else saved | vfslv:247, :348 | `a_rows_icon_is_monitored_then_read_only_then_unsaved`, `rows_show_their_status_and_path_and_a_group_folds` |
| DL-TIP-1 | A row's tooltip is the document's full path, or an untitled document's name | vfs:422-431 | `rows_show_their_status_and_path_and_a_group_folds` |
| DL-GROUP-1 | With groups, each view's group opens with a header whose chevron folds and unfolds its rows | vfslv:61-75 (`LVGS_COLLAPSIBLE`) | same |
| DL-SEL-1 | The list selects several rows: a plain click selects the row alone and switches to it; Command (Notepad++'s Ctrl) toggles a row and Shift selects from the selection mark to it, neither switching; a new current document is selected alone | vfs:362-381, vfslv:36-39, :319-335 | `clicks_select_one_toggle_or_extend_from_the_mark`, `several_rows_select_and_the_multi_file_menu_acts_on_them` |
| DL-KEY-1 | Enter switches to the selection mark's document. Clicking its current row focuses the list so Up, Down and Enter act there | vfs:362-381, :473-488, :603-619 | `clicking_the_current_row_keeps_document_list_keyboard_navigation`, `one_row_has_the_tab_menu_enter_switches_and_the_empty_area_opens_a_document` |
| DL-KEY-2 | Up and Down, the list view's own keys (Notepad++'s `LVN_KEYDOWN` takes Enter alone), select the row before or after the selection mark among the rows shown (a folded group's are not), alone, and mark it, clamped at the ends; with no mark shown either takes the first row; nothing switches until Enter. The list has no Move Up or Move Down, F2 or Delete, so those keys do nothing there | vfs:473-488 | `npp_core` `arrow_keys_step_from_the_mark_and_stop_at_the_ends`; `one_row_has_the_tab_menu_enter_switches_and_the_empty_area_opens_a_document` |
| DL-NEW-1 | A double click on the empty area opens a new document (`IDM_FILE_NEW`) | vfs:351-360 | same |
| DL-MENU-1 | A right click on a row outside the selection selects it alone; with one row selected it switches to that document and shows the tab's whole context menu (VIEW-TABCM-1, `tabContextMenu.xml` or Notepad++'s built-in one) | vfs:383-420, `src/NppNotification.cpp:1062-1151` | same, `the_document_list_lists_switches_sorts_closes_and_hides` |
| DL-MENU-2 | With several rows selected the menu is Close Selected files, Close Other files, Copy Selected Names and Copy Selected Pathnames: the closes are `fileCloseAllGiven` of the selected rows or of the others, in the list's order, asking about unsaved ones; the copies put each file name or full path on the clipboard followed by CR LF (`buf2Clipboard`) | `src/NppNotification.cpp:1066-1082`, `src/NppCommands.cpp:366-392`, `src/MISC/Common/Common.cpp:1061-1080` | `several_rows_select_and_the_multi_file_menu_acts_on_them`, `copied_names_end_with_crlf` |
| DL-COLOUR-1 | A row whose tab holds a colour (VIEW-TABCOL-1) is filled across its columns with that colour as an inactive tab shows it (`getIndividualTabColor(.., false)`), the current row too, which keeps a focus frame; Apply Color and Remove Color redraw the row at once | vfs:169-205, vfslv:272-292, `src/NppCommands.cpp:1307-1325` | `a_coloured_tab_fills_its_row` |

### Deviations

- **Columns.** The widths are read from `config.xml` but cannot be dragged, so a width is never
  written back from the panel (vfs:463-469 records a dragged width). Right-clicking the header or
  empty area toggles `Ext.` and `Path` (`fileSwitcherWithoutExtColumn`,
  `fileSwitcherWithoutPathColumn`) and persists them to `config.xml`; the group toggle stays in
  Preferences.
- **Sort order** approximates `lstrcmp`'s word sort: case-insensitive, lowercase first on a tie.
  The `MAX_PATH` text buffers of `ListViewCompareProc` are not modeled.
- **Icons** are Zed's (file, dot, lock, eye), not Notepad++'s bitmaps. Shift with Up or Down
  does not extend the selection, as a list view's would.
- **Groups** fold only by their chevron; the empty-area menu toggles `Ext.` and `Path`
  (`_hGlobalMenu`, vfs:512-520), while `fileSwitcherNoGroups` stays in Preferences.

## Document Map

`dm:` is `src/WinControls/DocumentMap/documentMap.cpp`. Zed v1.28.1's minimap stands for the map
(portability ledger, `rewritten`).

| Id | Behavior | Source | Test |
|---|---|---|---|
| DM-1 | View > Document Map (`IDM_VIEW_DOC_MAP`) shows the map or hides it; the map is one scaled copy of the active document, with the visible zone marked; a click or drag in it scrolls the editor | `src/NppCommands.cpp:1249-1269`, dm:32-59, :207-244, :510-620 | `the_document_map_is_the_active_editors_minimap` |
| DM-PEEK-1 | With Peek on document map enabled, the visible map temporarily shows the hovered inactive tab's live text, syntax, folds, wrap and scroll position. Hovering a document shown in either pane, leaving the tab, or disabling the preference restores the active map. Preview does not activate the document. | `src/NppNotification.cpp:718-763`, dm:61-91, :246-283 | `document_map_peeks_without_activating_the_tab` |

### Deviations

- The map sits inside the editor, not in a dock; it is Zed's `minimap.show` (`always` or `never`)
  with `display_in: active_editor`.
- The shown state is an in-memory override of Zed's editor settings: it lasts until the session
  ends or Zed's settings file changes. Notepad++ keeps it in `config.xml`'s docking state (M7).
- Zed's minimap uses its own scale and shares the rendered document's display map,
  including folded and soft-wrapped rows. The temporary preview is read-only.

## Folder as Workspace

`fb:` is `src/WinControls/FileBrowser/fileBrowser.cpp`. The panel is Zed's project panel
(`project_panel` at v1.28.1, its menu patched by FAW-MENU-1) inside Tessera's `FolderPanel`, one visible worktree per
root; files opened from File > Open stay invisible worktrees and never show here.

| Id | Behavior | Source | Test |
|---|---|---|---|
| FAW-PANEL-1 | View > Folder as Workspace (`IDM_VIEW_FILEBROWSER`) shows the panel or hides it; File > Open Folder as Workspace (`IDM_FILE_OPENFOLDERASWORKSPACE`) asks for a folder, shows the panel and adds it | `src/NppCommands.cpp:1211-1247`, `:325-359` | `folder_as_workspace_adds_roots_refuses_delete_and_hides` |
| FAW-PANEL-2 | File > Open Containing Folder > Folder as Workspace (`IDM_FILE_CONTAININGFOLDERASWORKSPACE`) adds the active document's folder as a root through FAW-ROOT-1, shows the panel and selects the file once the root is scanned (`launchFileBrowser`, `selectItemFromPath`); a document with no file does nothing; the folder is only read. `tessera-cli run` refuses it (it reaches a folder) | `src/NppCommands.cpp:273-295`, `src/Notepad_plus.cpp:7752-7824` | `the_containing_folder_becomes_a_root_with_the_file_selected` |
| FAW-KEY-1 | Up and Down select visible rows. Enter on a file opens it and focuses the editor. Enter on a folder toggles it open or closed. During rename, Enter confirms the name | fb:669-680; `src/WinControls/TreeView/TreeView.cpp:27-39` | live keyboard check |
| FAW-ROOT-1 | A folder that does not exist is ignored; one trailing separator is dropped; a root already there changes nothing; a folder inside a root is revealed in that root; a folder holding a root is refused with "A sub-folder of the folder you want to add exists"; folders compare case-sensitively, component by component | fb:109-127, :1047-1089 | `a_folder_is_added_once_and_never_nested_in_another_root`, `folder_as_workspace_adds_roots_refuses_delete_and_hides` |
| FAW-DROP-1 | Nothing dropped on the panel moves, copies, replaces or removes an entry: the tree accepts no drop (`addCanNotDropInList` for every node); files dropped from Finder open in the editor as `dropFiles` opens them; a drag from the panel to the editor still opens the file. Tessera's guard takes every mouse-up of a drag over the panel in the capture phase, before Zed's rows (whose Replace removes the destination before copying) see it. The Finder paths it opens are the ones last seen over the panel, cleared when the drag leaves the panel or the window and taken by the drop, so a cancelled drag's files never open on a later drop | fb:217-227, `src/Notepad_plus.cpp:4702-4762` | `a_drop_on_the_panel_moves_and_replaces_nothing`, `a_cancelled_finder_drag_opens_nothing_later` |
| FAW-DROP-2 | Folders dropped from Finder anywhere on the window become roots, each through FAW-ROOT-1, and the panel shows (`launchFileBrowser`); folders and files dropped together are refused with Notepad++'s "Invalid action" message and nothing opens; files alone open as before, in the pane under the drop. With Preferences' "Open all files of folder instead of launching Folder as Workspace on folder dropping" (`isFolderDroppedOpenFiles`) on, the folders are left out. A drop is read only: nothing on disk changes. Tessera catches a drop holding a folder in the capture phase from an element the status bar paints, before Zed's panes, which would add the folder as a root without these rules | `src/Notepad_plus.cpp:4702-4762`, `:4776-4781` | `a_drop_is_files_folders_or_refused`, `folders_dropped_on_the_window_become_roots` |
| FAW-MENU-1 | The context menu lists no entry that removes a file, offers Zed's previews or does nothing: no Trash, Delete, Undo, Redo (refused, FAW-GUARD-1), Zed's Open in Terminal (Tessera links no terminal), or Open Markdown Preview / Open SVG Preview (Tessera does not offer Zed's previews); Notepad++'s FileBrowser menus have no delete either. Zed's `project_panel` is vendored for it (portability ledger) | fb:400-448 | `the_context_menu_shows_no_dead_entry`, `the_context_menu_omits_markdown_and_svg_preview` |
| FAW-MENU-2 | Notepad++'s FileBrowser entries follow Zed's, through the vendored panel's `ExtraMenu`: a file's menu has Open (the file opens in the editor when it is on disk) and Copy File Name (its name on the clipboard, no line end); a root's and a folder's have Find in Files..., the Find in Files dialog with the folder as its directory; every entry has Explorer here as Reveal in Finder (the entry, folder or file, is selected in its parent's Finder window, `open -R`; Zed's own Reveal in Finder is left out) and cmd here as Open in Terminal (`open -a Terminal` at the folder, a file's parent, ADR 0011). Zed's Copy Path stands for Copy path, Remove from Project for a root's Remove, Open in Default App for Run by system. A path gone from disk does nothing. PowerShell here has no macOS counterpart. The empty area below the entries has Notepad++'s own menu (`EmptyAreaMenu`), Add (asks for a folder and adds it by FAW-ROOT-1) and Remove All (drops every root; the folders stay on disk), shown once there and on no root's menu, which loses Zed's Add Folders to Project | fb:400-448, :545-557, :844-969; `src/NppBigSwitch.cpp:532-545` | `notepad_plus_plus_entries_follow_the_entry_kind`, `the_empty_area_has_add_and_remove_all_and_a_root_neither`, `the_root_menus_entries_act_on_their_entry`, `the_context_menu_shows_no_dead_entry` |
| FAW-LOCATE-1 | The panel's toolbar has Locate Current File: the active document's row is selected when a root holds it | fb:146-190, :305-309, :489-496 | `locate_current_file_selects_the_active_document` |
| FAW-MOVE-1 | The panel moves, copies, renames and creates no entry: Notepad++'s FileBrowser menus have no New, Rename, Cut, Copy or Paste, its commands none either, and its label edit rewrites only the node's stored path, never the file. In the vendored `project_panel`, New File, New Folder, Rename, Cut, Copy, Paste (Paste from Finder included), Duplicate and both drop handlers do nothing, so no menu, key, action dispatched by name, double click on the empty area or drag reaches a file operation, and the menu lists none of them | fb:400-448, :812-989, :601-643 | `no_project_panel_action_changes_the_folder`, `the_context_menu_shows_no_dead_entry` |
| FAW-GIT-1 | Nothing starts `git`: Zed's git store tracks no repository any worktree finds, a folder's, a file's or an enclosing one (vendored `project`, portability ledger), so no scan is scheduled and a repository's filter or textconv driver never runs; `GIT_NO_LAZY_FETCH=1` stays in Tessera's environment as a backstop (ADR 0011) | Tessera rule (AGENTS.md, local only) | `a_repository_folder_starts_no_git`, `a_repository_runs_no_filter_driver`, `the_printed_environment_forbids_git_lazy_fetch` |
| FAW-SESSION-1 | Save Session, while the panel is shown, asks whether to save Folder as Workspace (No by default, as the dialog's box starts unticked); Yes writes the panel's roots, its selected item (`latestSelectedItem`) and, under each root, the expanded folders whose path starts with the root's, ignoring case, in the session file's `<FileBrowser>`. Load Session of a file with roots launches the panel from scratch (FAW-LAUNCH-1) with them | `src/NppIO.cpp:2937-2958`, `:2829-2835`; `src/Parameters.cpp:3668-3746`, `:4942-4958`; `src/WinControls/OpenSaveFileDialog/CustomFileDialog.cpp:818-834`; fb:1224-1233, :1568-1597 | `save_session_keeps_the_folder_as_workspace_roots_when_asked`, `load_session_restores_the_folder_as_workspace_roots` |
| FAW-LAUNCH-1 | Launching the panel with roots (`launchFileBrowser` from scratch) removes the roots there before and shows the panel; each root that is a folder is added by FAW-ROOT-1's rules (a root holding an earlier one refused with its message); once the roots are scanned, exactly the listed folders are expanded and every other one folded, the roots included (`applyExpandState`), then the selected item is selected, its folders opened to show it (`selectItemFromPath`) | `src/Notepad_plus.cpp:7752-7826`; fb:450-490, :1047-1125, :1601-1633 | `load_session_restores_the_folder_as_workspace_roots`, `the_first_folder_as_workspace_shows_the_roots_config_xml_keeps` |
| FAW-CONFIG-1 | config.xml's `<FileBrowser>` keeps the panel for the next run: the first View > Folder as Workspace of a run launches the panel (FAW-LAUNCH-1) with its roots, selected item and expanded folders; later ones hide and show the panel. File > Open Folder as Workspace and a folder drop launch it without them (`launchFileBrowser` with no roots). At quit the panel of the front window, if launched in that run, goes there whatever `-nosession` says (`saveFileBrowserParam`), and config.xml is written with the other preferences through the settings door; a run that never launched the panel leaves the element as it was | `src/NppCommands.cpp:1211-1247`, `:325-359`; `src/Notepad_plus.cpp:1048-1058`, `:4776-4782`; `src/NppBigSwitch.cpp:2972`; `src/Parameters.cpp:3785-3830`, `:5677-5720` | `the_first_folder_as_workspace_shows_the_roots_config_xml_keeps`, `quit_keeps_folder_as_workspace_in_config_xml`, `file_browser_reads_and_writes_its_roots` |
| FAW-CONFIG-2 | The panel reopens at launch when it was open at the last exit. config.xml's `<GUIConfig name="DockingManager">` holds a `PluginDlg` with `pluginName="Notepad++::InternalFunction"` and `id="44085"` (`IDM_VIEW_FILEBROWSER`); `isVisible="yes"` (only that value) makes the launch, after the session, perform View > Folder as Workspace's first launch with config.xml's roots (FAW-CONFIG-1), unless the panel is launched already. Under `-nosession` it reopens only when Preferences' "Panel state and -nosession" keeps Folder as Workspace (`multiInst` `folderAsWorkspace="yes"`). At quit, a run that launched the panel records whether it is open in that `PluginDlg`, written with the other preferences through the settings door; under `-nosession` `DockingManager` stays as read | `src/Parameters.cpp:7454-7468`, `:719-729`, `:7636-7650`, `:8295-8302`, `:8384-8420`; `src/Notepad_plus.cpp:897-933`, `:1061-1150`; `src/Notepad_plus_Window.cpp:311-318`; `src/menuCmdID.h:366` | `folder_as_workspace_reopens_at_launch`, `folder_as_workspace_reopens_under_nosession_only_when_kept`, `docking_manager_keeps_and_sets_internal_panels` |
| FAW-LINK-1 | Preferences > MISC.'s `isFawSymlinkAllowed` (`no` by default) off: the panel lists no symbolic link below a root, to a file or a folder, and so opens nothing through one; on: links are listed as Zed lists them. The value read when a folder is listed applies, so a change shows in the folder added next, as in Notepad++ (`getDirectoryStructure` runs when a root is added). The vendored `project_panel`'s `HideLinks` global carries it | fb:1009; `src/Parameters.cpp:7032`, `:8160` | `links_are_listed_only_when_allowed` |
| FAW-GUARD-1 | Zed's Trash, Delete, Undo and Redo (whose undo of a creation trashes), Open Markdown Preview, Open SVG Preview, and its git actions (Restore File, Add to .gitignore, Add to .git/info/exclude, File History, Open and Copy File Permalink, Clone) are stopped in the capture phase by a dispatch node around the panel, so neither the context menu nor a key reaches them; File > Move to Recycle Bin stays the only way Tessera removes a file | Tessera rule (AGENTS.md, ADR 0018) | `folder_as_workspace_adds_roots_refuses_delete_and_hides`, `every_refused_action_is_registered` |

Project-panel actions left enabled, none of which writes a file:

- Remove from Project (a root's menu): drops the worktree; the folder stays on disk, as
  Notepad++'s Remove does.
- Open, the splits, Find in Folder, Copy Path, Copy Relative Path, Compare Marked Files and Open
  in Default App (which hands the path to macOS on the user's click), fold and unfold, collapse
  and expand.

The git entries never appear: no repository is tracked in a root (FAW-GIT-1), so the menu hides
them; the guard holds if that changes. Adding a folder starts Zed's worktree scan and file watcher
on it, as opening a folder from Finder already did: reads only, no process, nothing on the network
(ADR 0011).

### Deviations

- Save Session asks "Save Folder as Workspace in the session too?" (No, Yes) after the save panel
  returns, where Notepad++'s save dialog has a checkbox (FAW-SESSION-1): GPUI's save panel takes
  no extra control.
- What Zed's project panel cannot express: it follows the active document (`auto_reveal_entries`
  is on), so the selected item Tessera saves can be the file last activated where Notepad++'s
  selection moves only by a click or a reveal; a folder Zed shows folded into its parent
  (`auto_fold_dirs`) is one row, while its expanded state is still saved and applied per
  folder; an expanded folder inside a git-ignored folder Zed has not loaded is expanded only
  once the scan reaches it, which may be after the launch applied the list. Expanded paths are
  matched to roots by Zed's worktrees, which compare paths component by component; Notepad++
  compares lowercase prefixes, so `/a/bc/x` also counts under a root `/a/b` there.
- With several windows (Notepad++ has one), quit saves the panel of the front-most window that
  launched it.
- With `isFawSymlinkAllowed="no"`, Notepad++ stops listing a folder at its first link (fb:1009
  returns from `getDirectoryStructure`, so the entries `FindNextFile` reaches after it are missing
  too); Tessera leaves out only the links (FAW-LINK-1). The cut depends on NTFS's listing order,
  which APFS does not share, so it cannot be reproduced, and the setting's stated purpose is to
  ignore links. Ticking the box shows Notepad++'s warning about link loops freezing it
  (`preferenceDlg.cpp:3580-3594`) nowhere: Zed's scanner does not loop on a link to a parent.
- With "Open all files of folder instead of launching Folder as Workspace on folder dropping" on,
  Notepad++ opens every file of a dropped folder (`doOpen` on the folder, `src/Notepad_plus.cpp:
  4730-4741`); Tessera opens only the files dropped (FAW-DROP-2).
- While the status bar is hidden (Post-it, distraction-free), FAW-DROP-2's catcher is not painted,
  and a folder dropped on the editor reaches Zed's pane, which adds it as a root without
  FAW-ROOT-1's rules and does not show the panel.
- Explorer here on a folder reveals it in its parent's Finder window, where Notepad++ opens the
  folder itself (`ShellExecute` "explore", fb:852-855): on macOS a folder can be a package
  (`x.app`, `.pkg`, `.workflow`) that opening would launch.
- The folder-updater thread is Zed's watcher. The toolbar's Fold All and Expand All are Zed's
  Collapse All and Expand All in a root's menu. Notepad++'s entries follow Zed's in each menu,
  where Notepad++ puts a file's Open first.

## Clipboard History

`ch:` is `src/WinControls/ClipboardHistory/clipboardHistoryPanel.cpp`.

| Id | Behavior | Source | Test |
|---|---|---|---|
| CH-PANEL-1 | Edit > Clipboard History (`IDM_EDIT_CLIPBOARDHISTORY_PANEL`) shows the panel or hides it; copies are kept from the panel's first showing, as Notepad++ joins the clipboard chain only when the panel's dialog is created | `src/NppCommands.cpp:1113-1128`, ch:317-321 | `clipboard_history_keeps_copies_and_inserts_them` |
| CH-ADD-1 | A copy equal to the newest entry changes nothing; one equal to an older entry moves to the top; any other goes on top; nothing is ever dropped (v8.9.9 has no cap) | ch:140-167, :224-252 | `a_copy_goes_on_top_once_and_nothing_is_dropped`, `clipboard_history_keeps_copies_and_inserts_them` |
| CH-ADD-2 | Only what Tessera wrote is recorded: the copy's capture takes the action, takes the pasteboard's `changeCount`, hands the action to the focused editor and reads the pasteboard as soon as that returns, in the same turn; the text is recorded only when the count rose by exactly one (GPUI's one `clearContents`) and did not move while it was read. A command that writes nothing (Cut in a read-only document) and a write queued after the copy are never read. Notepad++ needs no such check: its chain listener sees every copy (Deviations) | ch:342-354 | `a_command_that_writes_nothing_records_nothing`, `a_write_after_the_copy_is_not_recorded`, `a_write_raises_the_change_count` |
| CH-SHOW-1 | A label is the entry cut at 256 UTF-16 units, one fewer when the cut would split a surrogate pair, then `...` | ch:169-222 | `a_label_stops_at_256_utf16_units_without_splitting_a_pair` |
| CH-INS-1 | A double click replaces the active document's selection with the entry and focuses the document; the insert is an editor edit, so undo and `safe_save` stay the only paths | ch:254-311 | `clipboard_history_keeps_copies_and_inserts_them` |

### Deviations

- Notepad++ reads the clipboard on every `WM_DRAWCLIPBOARD`, including other programs' copies.
  Tessera reads the pasteboard only right after a copy it performs (Zed's Copy, Cut and Copy and
  Trim, seen in the capture phase and read after the dispatch, and the AI panel's Copy), and only
  when that copy changed it (CH-ADD-2): nothing in the background, no polling, so other apps'
  copies are not listed.
- The one window left: another app writing between the count taken before Tessera's copy and
  the read after it raises the count twice, so Tessera's own copy is not listed. Another app's
  text is never listed; closing the window needs a pasteboard lock macOS does not offer.
- The copy's action is dispatched a second time from the capture phase, so a capture listener
  for Copy, Cut or Copy and Trim above the workspace would see it twice; Tessera has none.
- No binary entries: Notepad++'s `CF_NPPTEXTLEN` copies (text with NULs) and its 257-byte binary
  label have no Zed counterpart; Zed's pasteboard text is kept whole.
- The history lives in memory for the app's life and is shared by every window.

## Character Panel

`acp:` is `src/WinControls/AnsiCharPanel/ansiCharPanel.cpp`, `alv:` is `asciiListView.cpp` beside it.

| Id | Behavior | Source | Test |
|---|---|---|---|
| CHAR-PANEL-1 | Edit > Character Panel (`IDM_EDIT_CHAR_PANEL`) shows the panel or hides it; its rows follow the active document's character set, and a document without one (Unicode, or ANSI with none chosen) reads as `CP_ACP`, Tessera's 1252 (ENC-SYS-1) | `src/NppCommands.cpp:1096-1111`, acp:41-45, :70-71, alv:31-39 | `the_character_panel_inserts_characters_and_cells` |
| CHAR-ROW-1 | 256 rows of Value, Hex (two upper-case digits), Character (NULL to US and Space for 0-32, DEL for 127, else the byte decoded in the code page), HTML Name, HTML Decimal and HTML Hexadecimal; the HTML columns only for `CP_ACP` and 1252: 32-126 and 160-255 numbered as themselves except `-` (U+2212), 128-159 by their Unicode values where 1252 has one | acp:55-67, alv:43-126, :128-447, :449-514, :516-575 | `rows_follow_the_code_page_and_fill_html_only_for_1252` |
| CHAR-INS-2 | The Character column inserts the byte itself: CR (13) stays a lone CR and LF (10) a lone LF whatever the document's EOL mode, as `SCI_ADDTEXT` adds it; Tessera applies it as one edit of the Notepad++ view at every selection, as typed text goes to every selection, each break an exception to the EOL mode, and every caret follows its byte; a locked editor (Edit › Read-Only, or an encoding reinterpretation in progress) takes no character from the panel, as it takes no typing | acp:163-194 | `the_character_column_inserts_a_break_byte_as_it_is`, `a_break_byte_goes_to_every_selection`, `a_locked_editor_takes_no_character` |
| CHAR-INS-3 | A click selects a row and focuses the panel; Enter inserts the selected row's character | acp:123-135 | `enter_inserts_the_selected_rows_character` |
| CHAR-INS-4 | The arrow keys move the row selection one row, clamped to the 256 rows (Down or Up with no row selected selects the first), and keep it in view; Enter then inserts that row's character | `src/WinControls/AnsiCharPanel/ListView.cpp:41-50` (a report list view, whose arrow keys move the selection), acp:69, :123-135 | `arrow_keys_move_the_row_selection` |
| CHAR-INS-1 | A double click on the Character column replaces the selection with the byte's character in the code page; on another column, with that cell's text; the document takes focus | acp:94-117, :163-221 | `the_character_column_inserts_the_character_and_others_their_text`, `the_character_panel_inserts_characters_and_cells` |

### Deviations

- An ANSI document without a character set holds Unicode text in Tessera, so the Character
  column inserts the 1252 character, which is what Notepad++'s raw byte shows in `CP_ACP`.

## Projects 1-3

`pp:` is `src/WinControls/ProjectPanel/ProjectPanel.cpp`; the file format is
[02-formats/project.md](02-formats/project.md).

| Id | Behavior | Source | Test |
|---|---|---|---|
| PRJ-PANEL-1 | View > Project > Project Panel 1-3 (`IDM_VIEW_PROJECT_PANEL_1`-`3`) shows that panel or hides it; each panel holds its own workspace; the root shows the workspace file's name, or Workspace for a new one, marked when unsaved | `src/NppCommands.cpp:1168-1198`, pp:341-398, :818-852 | `a_project_panel_opens_edits_and_saves_a_workspace` |
| PRJ-PANEL-2 | The root's menu opens a workspace (a file that is not one is refused with a message naming it, the tree unchanged), adds a project named Project Name, saves, and saves as; a save writes through Tessera's file door (`crate::fs::FilesDoor`, ADR 0018), refused while a document shows or loads the file, and a failed write says the workspace was not saved | pp:400-468, :1006-1018, :1092-1158 | same; `save_refuses_a_workspace_file_a_document_shows` |
| PRJ-PANEL-3 | A project's or folder's menu renames it (an empty name is refused), adds a folder named Folder Name, adds files, adds a directory's files (PRJ-ADD-2) and removes it, asking when it has content; a file's menu removes it, always asking | pp:1043-1100, :1165-1205, :1288-1393 | same |
| PRJ-PANEL-5 | Open Workspace with unsaved edits first asks "The current workspace was modified. Do you want to save the current project?" with Yes, No and Cancel: Yes saves (to its file, or through Save As for a new one) and stops if that fails or is cancelled, No goes on without saving, Cancel stops before the file dialog. Tessera's addition, since its file dialog and load do not block the panel: when the load lands, an edit made after the question (or, with no question, after the command) asks the question again, and the tree is replaced only once those edits are saved or answered No; Cancel keeps them | pp:935-962, :1092-1096 | `open_workspace_asks_before_replacing_unsaved_edits`, `an_edit_made_while_loading_is_asked_about` |
| PRJ-PANEL-4 | A double click on a file opens it; a file not on disk opens nothing and takes the invalid-file icon (PRJ-ICON-1) | pp:627-653 | `a_double_click_opens_a_file`, `the_tree_moves_folds_and_marks_missing_files` |
| PRJ-MENU-2 | The menus carry Notepad++'s entries in its order: the root's New Workspace, Open Workspace..., Reload Workspace, Save, Save As..., Save a Copy As..., Add New Project, Find in Projects...; a project's and folder's Move Up and Move Down before Rename and the rest; a file's Move Up, Move Down, Remove and Modify File Path | pp:256-331, `ProjectPanel.h:37-57` | `the_menus_carry_notepad_plus_pluss_entries` |
| PRJ-WS-2 | New Workspace with unsaved edits asks "The current workspace was modified. Do you want to save the current project?" (title New Workspace; Yes saves first, No goes on, Cancel stops), then shows an empty tree titled Workspace with no file | pp:1020-1046 | `new_and_reload_workspace_ask_about_unsaved_edits` |
| PRJ-WS-3 | Reload Workspace with unsaved edits asks "The current workspace was modified. Reloading will discard all modifications. Do you want to continue?" (Yes reloads, No keeps the edits); a workspace file gone from disk, or a new workspace, says "Cannot find the file to reload."; a file that no longer loads keeps the tree. Tessera's addition, as its load does not block: an edit made after the question keeps the tree | pp:1116-1144 | same |
| PRJ-WS-4 | Save a Copy As... writes the tree to the chosen file through the file door (PRJ-PANEL-2), paths made relative by `getRelativePath` for the copy's folder, and keeps the panel's file and unsaved mark; a copy over the panel's own file is a save | pp:1146-1151, :1250-1270, :533-546 | `save_a_copy_as_keeps_the_workspace_and_its_mark` |
| PRJ-MOVE-1 | Move Up and Move Down swap a node with its previous or next sibling (a project with a project) and mark the workspace unsaved; at the end of its list nothing changes | pp:1061-1073; `WinControls/TreeView/TreeView.cpp:599-678` | `npp_core` `move_up_and_down_swap_siblings`; `the_tree_moves_folds_and_marks_missing_files` |
| PRJ-DND-1 | A folder or file dragged onto a project or folder moves to the end of its children and marks the workspace unsaved; the root and projects do not drag, and nothing drops on the root, a file, the node itself, a node inside it or the folder already holding it. Tessera's addition: a drop that would nest past PRJ-FMT-5's 256 levels is refused | pp:106-111, :149-152, :809-813; `TreeView.cpp:506-597` | `npp_core` `a_drop_moves_a_node_into_a_project_or_folder`; `the_tree_moves_folds_and_marks_missing_files` |
| PRJ-FOLD-1 | A loaded workspace shows the root open and its projects and folders folded; a chevron, or a double click on a project, folder or the root, folds and unfolds it, with an open or closed folder icon; adding a folder, files or a directory's files opens the parent, and adding a project opens the root. The fold is not written to the file | pp:386, :789-807, :927, :1013-1014, :1306, :1386 | `the_tree_moves_folds_and_marks_missing_files` |
| PRJ-ICON-1 | A file not on disk when the workspace loads, when it is double-clicked or when its path is modified shows the invalid-file icon (a warning in the error color) | pp:98-101, :604, :627-653, :1240-1242 | same |
| PRJ-PATH-1 | Modify File Path opens `FileRelocalizerDlg`, a modal titled "Change file full path name" whose one box holds the file's full path, selected, with OK and Cancel: OK (Enter) gives the box's text as `GetDlgItemText` reads it into a `MAX_PATH` buffer (at most 259 UTF-16 units, cut before a surrogate pair the limit would split), and a path that differs, an empty one too, replaces the file's, the icon following whether it exists and the workspace marked unsaved; the same path changes nothing; Cancel (Escape) keeps the path. A tree changed under the dialog is left alone | pp:1214-1245, :1392-1466; `WinControls/ProjectPanel/ProjectPanel.rc:30-39` | `npp_core` `the_path_box_gives_at_most_259_utf16_units`; `modify_file_path_asks_in_a_dialog`, `the_tree_moves_folds_and_marks_missing_files` |
| PRJ-HIDE-1 | Hiding a panel (its View command) with unsaved edits asks `checkIfNeedSave`'s "The workspace was modified. Do you want to save it?", titled with the workspace file's name or the panel's: Yes saves and hides once saved, No hides with the edits kept, Cancel keeps the panel shown; a clean panel hides without asking | pp:224-254; `src/NppCommands.cpp:1176-1190` | `hiding_an_unsaved_workspace_asks_to_save_it` |
| PRJ-QUIT-1 | Quit asks `checkIfNeedSave`'s question (PRJ-HIDE-1) of each window's Project Panels 1, 2 and 3 in turn, shown or hidden, after `fileCloseAll`'s questions and whatever they answered; Yes saves through the file door, No goes on, and Cancel or a failed save stops the quit before the next panel is asked. In snapshot mode, where `fileCloseAll` asks nothing, the workspaces are asked before the snapshot, and Cancel writes no session. A window that is not the last closes as an instance exits: after its documents' questions, whatever they answered, its own panels are asked the same way, and a Cancel keeps the window | `src/NppBigSwitch.cpp:2964-2989`, `src/Notepad_plus.cpp:1026-1046`, pp:224-254 | `quit_asks_about_each_unsaved_workspace_after_the_documents`, `snapshot_quit_asks_about_unsaved_workspaces`, `closing_a_window_asks_about_its_unsaved_workspaces` |
| PRJ-KEY-1 | A click or right click selects a node and gives the tree the keys. Up and Down move the selection through the rows shown (the tree view's own keys; with none selected, the root). Command+Up and Command+Down (Notepad++'s Ctrl, `ProjectPanel.h:56-57`) are Move Up and Move Down (PRJ-MOVE-1), the selection following the node; Enter opens a file (PRJ-PANEL-4) and folds or unfolds a project, folder or the root; Delete (either Mac delete key) is the menu's Remove of a project, folder or file, asking as it asks; F2 renames a project or folder and edits a file's label, which replaces the name at the end of its path (an empty label is refused), the icon following whether the new path exists; the root takes neither Delete nor F2 (its label edit is dropped, pp:685-686). The keys are a layer loaded after the menu keys in the panels' context, so they win while a panel has the focus, as Notepad++ hands a docked panel its key before its accelerator table (F2 is Next Bookmark there) | pp:747-787, :1049-1051, :681-724; `src/Notepad_plus_Window.cpp:456-473`, `src/winmain.cpp:990-992` | `npp_core` `a_files_label_edit_renames_the_name_in_its_path`; `the_tree_takes_notepad_plus_pluss_keys` |
| PRJ-PANEL-6 | The workspace menu's Find in Projects... opens the Find window on its Find in Projects tab with this panel alone checked (SRCH-FIP-1) | pp:280, :1159-1163; `NppBigSwitch.cpp:548-559` | `find_in_files::tests::find_in_projects_searches_the_checked_panels` |
| PRJ-CONFIG-1 | config.xml's `<ProjectPanels>` keeps each panel's workspace file for the next run. A panel loads its file when it is launched, the first time it shows in a run: at launch the panels open at the last exit (PANEL-KEEP-1), the others at their first View > Project Panel n, Switch to Project Panel n or workspace file opened (PRJ-CONFIG-3); a panel never shown is not loaded. The read is Open Workspace's, bound through `safe_save` off the UI thread (PRJ-FMT-7); a file that is not there, or does not load, gives the new workspace (Workspace, no file) with no message; an edit or another workspace in the panel before the read lands keeps it | `src/Notepad_plus.cpp:7865-7873`, pp:113-115, :341-356, :391-398; `src/Parameters.cpp:3834-3851` | `a_launched_project_panel_loads_config_xmls_workspace`, `a_workspace_landing_before_the_launch_read_is_kept` |
| PRJ-CONFIG-2 | At quit, once every panel has answered PRJ-QUIT-1's question, each panel launched in the run puts its workspace file in config.xml's `<ProjectPanels>`, whatever `-nosession` says: the file it last opened or saved to, so a panel switched to another workspace, or a new one saved, is named there, and `""` for a new workspace or one whose file did not load; a panel never launched keeps the file read, there or not. config.xml is written with the other preferences through the settings door, the three panels in order (CFG-WRITE-1). Tessera's addition, as it has several windows: the first window that launched a panel gives its file. Each Notepad++ instance writes its own `<ProjectPanels>` as it exits, so the last to exit names the files: a window closed before quit records the files of the panels it launched when it closes, and at quit the windows left record theirs over them; a panel no window left launched keeps the closed window's file | `src/Notepad_plus.cpp:1026-1046`; `src/NppBigSwitch.cpp:2971`, `:3026`; `src/Parameters.cpp:1980-1985`, `:5646-5672` | `quit_writes_the_project_panels_workspaces_to_config_xml`, `closing_a_window_asks_about_its_unsaved_workspaces` |
| PRJ-CONFIG-3 | A workspace file opened as a document (FILE-OPEN-EXT-1, from the command line, Finder or File > Open) goes to Project Panel 1 as `doOpen` sets it there (`setWorkSpaceFilePath(0, …)`, then `launchProjectPanel`): a panel not launched yet launches on it, and config.xml's earlier file for panel 1 does not load over it (PRJ-CONFIG-1); quit names it in config.xml (PRJ-CONFIG-2), and it becomes the file Panel 1 reopens (PRJ-CONFIG-4) | `src/NppIO.cpp:338-345`; `src/Notepad_plus.cpp:7865-7910` | `a_workspace_opened_as_a_file_is_panel_1s_in_config_xml`, `a_workspace_extension_file_opens_in_project_panel_1` |
| PRJ-CONFIG-4 | A panel launched before in the run reopens config.xml's workspace file for it each time `launchProjectPanel` runs again: View > Project Panel n showing it, Switch to Project Panel n whether shown or not. That file is the one read at launch, or the workspace last opened as a file for Panel 1 (PRJ-CONFIG-3), or one a closed window recorded (PRJ-CONFIG-2), so a panel switched to another workspace goes back to it. `openWorkSpace` without `force`: a tree with that file stays as it is; a tree with another file asks `saveWorkspaceRequest`'s question (`ProjectPanelOpenDoSaveDirtyWsOrNot`) about unsaved edits first, Yes saving, No going on and Cancel keeping the tree, also when config.xml names no file; a new workspace is replaced without a question, as the hide asked `checkIfNeedSave` already (PRJ-HIDE-1). A file that is not there, or does not load, keeps the tree with no message. The read is Open Workspace's; an edit made meanwhile keeps the tree | `src/Notepad_plus.cpp:7904-7907`; `src/NppCommands.cpp:1168-1208`; pp:341-389, :935-962 | `a_project_panel_shown_again_reopens_config_xmls_workspace`, `hiding_an_unsaved_workspace_asks_to_save_it` |

### Deviations

- `IDM_VIEW_SWITCHTO_PROJECT_PANEL_1`-`3` are in Notepad++'s shortcut table only
  (`src/Parameters.cpp:391-393`), not in a menu, so they are Tessera actions
  (`tessera::SwitchToProjectPanel1`-`3`) that show and focus the panel, not menu commands.
- The invalid-file icon is Zed's warning icon, and the folder icons are Zed's, where Notepad++
  draws its own bitmaps (pp:98-101).
- Add Folder is refused, and Add Files from Directory stops, where the tree would pass
  PRJ-FMT-5's 256 levels.

## Panel state at launch (PANEL-KEEP-1)

Every other panel reopens as Folder as Workspace does (FAW-CONFIG-2): one open at the last exit
(its DockingManager `PluginDlg`, by command: Function List 44084, Document List 44070, Clipboard
History 42052, Character Panel 42051, Projects 1-3 44081-44083, Document Map 44080, with
`isVisible="yes"`) opens again in the front window after the session
(`src/Notepad_plus.cpp:897-933`; `src/Notepad_plus_Window.cpp:311-318`). Under `-nosession` it
reopens only when Preferences' "Panel state and -nosession" keeps it: `multiInst`
`clipboardHistory`, `documentList`, `characterPanel`, `documentMap`, `fuctionList` for their
panels and `projectPanels` for the three Projects (`src/Parameters.cpp:6948-6961`;
`npp_core::formats::session::panel_reopens`). At quit, whether each is open in the front window
is recorded in its `PluginDlg` and written with config.xml; under `-nosession` DockingManager
stays as read (`src/Notepad_plus.cpp:1061-1150`, `src/Parameters.cpp:8295-8298`). Departure: a
Zed dock shows one panel at a time, so of two panels kept in one dock the later opens in front.
DockingManager alone decides: the dock state Zed saves for a workspace, and its
`default_dock_state` for an empty one, are not restored (vendored `Dock::restore_serialized_state`).
Tests `panels_open_at_the_last_exit_reopen_at_launch`, `panels_reopen_under_nosession_only_when_kept`,
`a_new_window_does_not_take_zeds_saved_docks`.
