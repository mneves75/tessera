# M5 plan: commands, shortcuts, macros, Run, hashing

Written by the Fable planner on 2026-11-16 from source reading only; nothing built or run. Verdict:
**experiment first**. Roots: **R** = repository, **Z** = Zed v1.28.1 crates
(`~/.cargo/git/checkouts/zed-a70e2ad075855582/e8bc16a/crates/`), **N** = Notepad++ v8.9.9
`PowerEditor/src/`. Branch facts are from `feat/command-wave` (191 of 480 performed).

## Objective and acceptance

All 61 M5 rows of `docs/specs/command-wave/map.md` are performed or carry a recorded reason. Done when:

- `shortcuts.xml` round-trips byte-exact;
- the keymap holds only Tessera's bindings, and menus show them;
- macro replay fixtures pass;
- `command-coverage.md` has no "missing" row without a reason;
- `./init.sh --app` is green and each flow is checked live.

## Findings that change the brief

1. **48 of 61 rows can be performed without vendoring; 13 get reasons by default.**
   - Tab colours (6): the only hook, `Pane::set_render_tab_bar` (`Z/workspace/src/pane.rs:868`), replaces
     the whole tab bar; a tint hook means vendoring `workspace` (55,096 lines per bump).
   - Non-printing toggles (2) and wrap symbol (1): Zed always draws invisibles
     (`Z/editor/src/display_map/invisibles.rs:38`); these need vendored `editor` (191,779 lines).
   - RTL/LTR (2): needs GPUI text layout.
   - New Instance (2): needs multi-instance rules, which are M2's.
2. **Run cannot be only `/bin/zsh -c`.** Notepad++ uses `ShellExecute "open"`
   (`N/WinControls/StaticDialog/RunDlg/RunDlg.cpp:238`). The shipped commands are URLs and
   `$(NPP_FULL_FILE_PATH) … -multiInst` (`N/MISC/Common/NppConstants.h:447-449`).
3. **Four dependencies beyond the brief's two:** the XML tree on `feat/m4-formats`
   (`crates/npp_core/src/formats/xml.rs`) with the shortcut parse and save flags (`N/NppXml.h:63-86`); a
   `config.xml` slice for `shortcutsXmlHMAC` (M7); M3's dialog for type-3 macro steps
   (`N/NppCommands.cpp:123`); three chapters that do not exist yet.
4. **Other facts the design rests on:** Zed binds Enter, Backspace and arrows through the keymap, and has
   58 `cmd-k` chords. Menu key equivalents and check marks are fixed at `set_menus`
   (`Z/gpui_macos/src/platform.rs:346`); enablement is per action type
   (`Z/gpui/src/platform/app_menu.rs:341`). On macOS a binding always beats ⌥-character input
   (`Z/gpui_macos/src/events.rs:142`).

## Decisions

| Topic | Chosen | Strongest rejected |
|---|---|---|
| Command path | Every menu item and command shortcut dispatches `NppCommand{id}`. The handler gates trust, performs, then records, matching Notepad++'s `WM_COMMAND`, which records after the command runs (`N/NppCommands.cpp:4418-4614`, 194 recorded ids). Ranges 20000+, 21000+ and Window MRU get a ranged action. | `capture_action` per Zed type at the workspace root (`Z/workspace/src/workspace.rs:8712`, `Z/gpui/src/elements/div.rs:459`): loses the id where two commands share an action. |
| Editor steps | `observe_keystrokes` (`Z/gpui/src/app.rs:2705`) plus `EditorEvent::InputHandled` (`Z/editor/src/input.rs:2917`), as Zed's vim does (`Z/vim/src/state.rs:761`). Pane editors only. One generated SCI↔Zed table covers the 100-odd messages of `isMacroable` (`N/WinControls/shortcut/shortcut.cpp:925`). Cut, Copy and Paste record as SCI steps (`N/NppCommands.cpp:4617`). | Recording keystrokes: not Notepad++'s file format. |
| Playback | `crates/tessera/src/playback.rs`. Steps run back to back in one update, each on the editor active at that moment (`N/NppCommands.cpp:104`), through synchronous `FocusHandle::dispatch_action` (`Z/gpui/src/window.rs:637`). Dispatch walks the last drawn frame and skips a target it lacks (637-644), so after a step that may change the active editor (Next Tab, a file command) playback draws a frame first. File commands are awaited: the `Save` action detaches its task (`Z/workspace/src/workspace.rs:4464-4482`, 8299-8306), so playback runs `save_active_item` and `close_active_item` and waits for each. One undo per document (`N/NppCommands.cpp:83-153`). A macro with an unmapped step is refused whole. | `Window::dispatch_action`: deferred (`window.rs:2761`) and focus-dependent. |
| Keymap | `clear_key_bindings` (`app.rs:2738`), then three layers: Tessera's base (pickers, search bar, native editing; no chords), Notepad++ defaults (`N/Parameters.cpp:103`, 369 rows) through Ctrl→⌘, then `shortcuts.xml`. File bindings use `KeyBinding::load` (`Z/gpui/src/keymap/binding.rs:51`). `set_menus` follows every change. | Overlay on Zed's defaults: hidden bindings, and ⌘K waits on chords. |
| Collisions | A chord macOS reserves (⌘Q, ⌘H, ⌘M, ⌘Tab) or that types a character (⌥C) moves to its ⌃ form at run time. The file keeps the Windows keys. | Bind anyway: Quit is lost, or ç. |
| Trust | HMAC-SHA256 (`N/MISC/hmac/hmac.h:24`) over the bytes parsed, once. Key behind a `KeyStore` trait (Keychain; `cx.write_credentials`, `app.rs:1907`). Gate as `N/NppCommands.cpp:4330-4375`. | HMAC in Zed's database: `config.xml` would not round-trip. |
| Run | `extractArgs` (`RunDlg.cpp:46`); a URL or document opens, anything else starts directly with an argv, no shell: variables expand as text, as Notepad++'s do, and the arguments split by the Microsoft C runtime's rules (revised 2026-11-16 after Codex m5d). | `/bin/zsh -f -c` with values in the environment: an arithmetic subscript in `$(( ))` executes a value. |
| Libraries | `md-5`, `sha1`, `sha2`, `hmac`: already locked. Locale order uses macOS's `CFStringCompareWithOptionsAndLocale` through the locked `core-foundation` (main session's decision, 2026-11-17; `icu_collator` dropped). | Ports of `N/MISC/sha*`; ICU collation, which is not the macOS user locale's order. |
| Limit: `shortcuts.xml` ≤ 16 MiB | The file is read whole, hashed and parsed into a tree before the menus exist; a file of a few hundred shortcuts and macros is kilobytes, so 16 MiB is far past real use and still bounds the memory and launch time a corrupt or hostile file can take (SHORT-PARSE-1). | No limit, as Notepad++: one bad file can stall launch. |
| Limit: a macro ≤ 100,000 steps | Playback dispatches every step synchronously on the main thread inside one undo group; recorded macros run to hundreds of steps, and this bounds the freeze and the undo entry. | No limit: a pasted or generated macro freezes the window. |
| Limit: Run output log ≤ 1 MiB | Tessera does not wait for a Run child and pipes its stdout and stderr to its own log (ADR 0019); the cap stops a chatty or endless child from filling the disk. | Discard the output: a failing command leaves no trace. |

## Tickets

`T` = `rustup run 1.98.1 cargo test`. Named tests fail first. New work lives in
`crates/tessera/src/commands/{macros,run,tools,settings}.rs` beside the wave's modules.

1. **Seam probes** (`crates/tessera/src/command_seams.rs`; `seams.rs` holds M1's), and a generated
   `docs/specs/m5-commands/collisions.md` for the owner. Tests: `funnel_binding_is_found_for_its_menu_item`,
   `observer_sees_pane_editor_motion_only`, `typed_text_arrives_as_input_handled`,
   `dispatch_reaches_unfocused_editor`, `playback_is_one_undo_per_document`,
   `save_then_close_does_not_prompt`, `eol_inlays_do_not_take_the_caret`.
   Results (2026-11-16): six hold. `save_then_close_does_not_prompt` fails: Close dispatched right
   after Save asks "This buffer contains unsaved edits", because the save is asynchronous. Playback
   therefore awaits each file command's task before the next step (the red-team row's fallback);
   the probe stays, ignored with that reason. `dispatch_reaches_unfocused_editor` also shows a
   background tab's editor is not reached, so playback acts on the active editor only.
2. **Chapters:** `docs/spec/02-formats/shortcuts.md`, `06-commands.md`, `09-macros-run-tools.md`; ADR 0019 (0014–0018 are taken on other branches)
   for child processes and the Keychain item; ledger rows.
3. **Tables:** `tools/gen_shortcuts.py --check` writes `crates/npp_core/src/shortcut_table.rs`. Tests:
   `defaults_match_parameters_cpp`, `recordable_ids_match_nppcommands`.
4. **Format:** `crates/npp_core/src/formats/shortcuts.rs`. Tests: `shipped_file_round_trips_byte_exact`,
   `plugin_commands_survive` (a deviation: `Parameters.cpp:5070` drops them), `malformed_and_huge_are_refused`.
   Results (2026-11-17, after the m4-formats merge): done, with `feeders_follow_parameters_cpp`;
   M4's tree gained an additive `Flavor::Shortcuts` (`loadFileShortcut`/`saveFileShortcut` flags).
   Writing appends the five sections at the end of the root, as `writeShortcuts` does. Nothing
   reads or writes the file on disk yet: that waits on the settings door
   (`safe_save::settings::Root`, feat/m4-languages), behind one function in `keymap.rs` that sets
   `UserShortcuts`. Save Current Macro, Run Multiple Macros, the Run menu's saved commands,
   Trust (`config.xml`'s HMAC) and the Mapper wait on it too.
5. **Keys:** `crates/npp_core/src/keys.rs`. Tests: `ctrl_maps_to_cmd`, `reserved_chords_move_and_are_reported`,
   `conflicts_match_shortcut_mapper` (`N/WinControls/Grid/ShortcutMapper.h:103`).
6. **Keymap, funnel, menu rebuild** (`keymap.rs`, `menus.rs`, `main.rs`; `Coverage` gains a reason). Tests:
   `keymap_holds_no_zed_binding`, `no_base_binding_shadows_a_default`, `every_missing_row_has_a_reason`,
   `window_menu_lists_open_tabs`. 4 rows.
   Results (2026-11-16): Zed's keymap is cleared; base layer `keymap-base.json`, then the defaults,
   which include the Scintilla keys linked to a menu command that carry ⌘ (Undo, Redo, Select All).
   No `shortcuts.xml` layer until ticket 4. The four rows are performed; the app was not run live.
   Results (2026-11-17, ticket 4): the file is applied to the menu keys before they are mapped, not
   loaded as a third layer, so a moved key frees its default chord (rejected: a layer on top, which
   leaves the old default bound). `npp_core::keys::bindings(layout, &Shortcuts)` replaced
   `default_bindings`; the app reads the parsed file from `keymap::UserShortcuts`.
7. **Trust.** Tests: `imported_file_blocked_until_validated`, `outside_edit_blocks`, `validate_unblocks`. 1 row.
8. **Macros** (5 rows). Tests: `recording_matches_fixture`, `cut_copy_paste_record_as_sci`,
   `search_bar_typing_not_recorded`, `unmapped_step_refuses_macro`, `run_to_eof_stops_as_notepad`
   (`N/NppBigSwitch.cpp:1759-1790`), `saved_macro_round_trips`.
9. **Run** (4 rows, plus cmd and PowerShell → Terminal). Tests: `variables_expand_as_rundlg`,
   `values_reach_the_program_as_literal_argv` (was `hostile_file_name_runs_nothing_extra`), `url_opens_not_executes`.
   Results (2026-11-16): pure half in `npp_core::run` (extractArgs, `%NAME%`, the eleven `$(NAME)`,
   launch); app half in `commands/run.rs` behind a `Host`; cmd and PowerShell open Terminal. Open:
   nothing calls `run_line` until the Run dialog and ticket 4 exist; the shipped New Instance
   command opens Tessera without its file, since an opened path takes no arguments (M2).
   View Current File in Firefox, Chrome and Edge open the saved file with `open -a`, greyed out when
   Launch Services cannot find the browser.
10. **Shortcut Mapper** (1 row). Tests: `five_tabs_list_their_commands`, `modify_writes_file_and_rebinds`,
    `conflict_shown_not_bound`.
11. **Hashing** (12 rows). Tests: `digests_match_vectors`, `selection_hash_uses_document_bytes_and_stops_at_nul`
    (`N/NppCommands.cpp:3598-3679`), `file_hash_streams`.
    Results (2026-11-17, after the M1 merge): the four "into clipboard" rows hash each break's own
    bytes (`commands::document_view`); the eight dialog rows (Generate..., Generate from files...)
    are not started.
12. **Sorts and Column Editor** (9 rows; `Sorters.h`). Tests: `integer_sort_matches`, `decimal_sorts`,
    `locale_sort` (unverified until a Windows fixture exists), `column_number_sequences`.
13. **Window and view** (10 rows: Always on Top, Post-It, Distraction Free, Hide Lines, Summary, Debug Info,
    arguments, Path Completion, Print ×2). One state test each.
    Results (2026-11-16): Always on Top, Debug Info and Command Line Arguments done. Hide Lines
    withdrawn: Zed's folds and replace blocks delete the hidden range as a unit. Waits on M1's registry: Summary (done 2026-11-17 after the M1 merge, VIEW-SUM-1). Post-It and Distraction Free done later the same day, keeping the
    menu bar and title bar. Path Completion done 2026-11-19 (EDIT-PATHC-1). Not attempted: Print ×2 (NSPrintOperation).
14. **Show End of Line and All Characters** by inlays (`Z/editor/src/inlays.rs:153`), 2 rows. Test:
    `mixed_endings_show_their_own_mark`.
    Waits (2026-11-16): each break's own ending lives in M1's registry (`documents.rs` on
    `feat/m1-encodings`); Zed keeps one line ending per buffer.
    Results (2026-11-17, after the M1 merge): done in `commands/symbols.rs` (VIEW-SYM-1), with
    `all_characters_sets_both_and_follows_them` and check marks on all three Show Symbol items.
15. **Exit:** coverage regenerated, flows listed pass or fail, adversarial review of 7 and 9.

Row sum: 4+1+5+4+1+12+9+10+2 = 48, plus 13 reasons.

**Order.** 2 goes first. 3, 4, 5 and the pure halves of 11 and 12 run beside 1. Ticket 6 waits for 1, 3
and 5; tickets 7–10, 13 and 14 wait for 6. Ticket 4 needs the m4 tree. Tickets 11, 13 (Summary) and 14
need M1's registry (`crates/tessera/src/documents.rs` on `feat/m1-encodings`). Tests inject the key store
and the process spawner; none touches the login Keychain or spawns a real command.

## Red-team: failed six months on

| Cause | Trigger | Cost | Cheapest experiment |
|---|---|---|---|
| The SCI↔Zed table is approximate (word boundaries, `VCHOME`, rectangular messages, autoclose on replay) | A user's Notepad++ macro | Silent wrong edits | Before ticket 8, class each message exact, approximate or none against 20 macros captured on the reference build |
| The key rule is unusable (⌘H, ⌘Q, ⌥ letters on a pt-BR or US-International layout) | First day of typing | Rule, Mapper and docs redone | Ticket 1's collision list, read by the owner |
| Zed's file actions are asynchronous | The shipped macro "Trim Trailing Space and Save" (42024, 41006), then Close | A prompt, or the wrong tab edited | `save_then_close_does_not_prompt` |

## Open questions, with defaults

1. Base branch: `feat/m5-commands` from `feat/command-wave`, merging the m4 XML tree first.
2. Vendoring: none; the 13 reasons stand. The alternative is vendoring `workspace` for the six tab colours.
3. Editor navigation keys: macOS-native (⌥← word, ⌘← line). Only `ScintillaKeys` entries the user's file
   changes apply Ctrl→⌘.
4. Mapper modifiers: Notepad++'s three; ⌃ is never stored.
5. HMAC before M7: M5 patches only that `GUIConfig` in `config.xml`.
6. Type-3 steps before M3 merges: kept and written back; playback refuses that macro by name.
7. `.zshenv`: skipped (`-f`); PATH comes from ADR 0012's capture.
