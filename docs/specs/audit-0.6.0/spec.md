# Security audit fixes (0.6.0)

The 2026-11-28 source security audit run 2 (deep profile, source ref `572deb31`, out-of-tree run
record `dev-scratch/notepad++_macos/security-audit/run-2/`) left fifteen independently verified
`needs_validation` records after wave 1, plus eight wave-2 candidates still in validation. The
audit's agents were source-only and had no sandbox, so none of these records is `confirmed`. This
feature fixes each record, or names why not. Each fix proves itself with the record's own local
validation plan, used as a failing test where AGENTS.md allows a test. A test that cannot go red
on the base commit is recorded as "not reproduced", and the fix still lands when the source
defect is plain.

Notepad++ compatibility is the product. A fix that changes Notepad++-cited behaviour names the
Notepad++ source, says why Tessera differs, and records the difference in the owning chapter or
ADR.

## Decisions (one per record)

| Record (fingerprint, shortened) | Decision | Ticket |
|---|---|---|
| `build.sh:build-root-writer-unchecked-before-sign` | Staging and the extension work folder come from `mktemp -d`, never a predictable name. A build root or target folder that is group- or other-writable, or owned by someone else, is refused. A `noowners` volume stays allowed: on this Mac the only accounts (501, 502) are admins, so no lower-trust writer exists (observed 2026-11-28 with `mount` and `dscl`). Recorded as an accepted residual. | 04 |
| `ai_panel.rs:proposal-diff-shows-format-characters-unencoded` | `proposal_snippet` uses the editor's own `is_invisible` predicate. The chat answer is shown through the same encoding. The text written stays byte-exact. | 03 |
| `commands/run.rs:run_line:bare-program-classified-against-document-folder` | A program with no `/` is a program and is looked up on `PATH`; it is never classified against the document folder. An explicit path that classifies as a document goes through `links::checked_file_target` before `NSWorkspace`. ADR 0019 gets a dated revision line. Notepad++ hands the bare name to `ShellExecute` (`RunDlg.cpp:238`); macOS has no equivalent, and searching the current folder first is the Windows behaviour that Unix `PATH` rules exist to avoid. | 01 |
| `tessera_tools.rs:repaint_editor_overlays:highlight-regex-aggregate-unbounded` | A rule whose find returns Boost's complexity error is switched off for that buffer until the rule or the buffer changes, so the cost never repeats on each repaint. Measure one capped find (the record's case A/B harness) and report it; if one find exceeds 100 ms in release, the overlay scan leaves the UI thread (ticket 01 reports back first). | 01 |
| `faw:context-menu-markdown-svg-preview-bypasses-link-gate-and-read-bounds` | Markdown Preview and SVG Preview join `REFUSED` (FAW-MENU-1), and `cli_server`'s action builder refuses them too. Tessera does not offer Zed's previews. | 03 |
| `find_in_files:every-view-retained-without-aggregate-bound` | A file with no hit is dropped as soon as it is searched. A file with hits keeps only the lines its hits name, never the whole view. A disk file is read once per `(dev, ino)` per search. | 01 |
| `lexilla:LexFortran.cxx:GetContinuedPos:unbounded-past-end-scan` | Each `GetContinuedPos` loop stops at `styler.Length()`. Ships as a vendored patch with a `Tessera:` comment, a ledger row and `SHA256SUMS`. | 02 |
| `npp_core/xml_tags:matched_tags_pos:find_close_angle-quadratic` | Bound each forward `>` scan by the previous candidate, so successive scans no longer overlap and the total stays linear. The results for every existing `xml_tags` test stay identical. | 01 |
| `npp_regex/g_findLock:held-across-boost-find:ui-starvation` | `g_exceptionMessage` in the vendored `BoostRegExSearch.cxx` becomes `thread_local` (patch + ledger + `SHA256SUMS`). `g_findLock` is removed once a read of every file-scope static shows it guards nothing else; otherwise it narrows to that state. | 01 |
| `plugin_rpc:client:profile-usr-subpath-includes-usr-local` | `SYSTEM_ROOTS` names `/usr/bin`, `/usr/lib`, `/usr/libexec`, `/usr/sbin` and `/usr/share` instead of `/usr`. That list also drives the PATH filter and interpreter approval, so an interpreter under `/usr/local` is refused. ADR 0020 records it. | 02 |
| `tessera-fs:load-passthrough-unbounded-worktree-config-reads` | `TesseraFs::load` reads through the same bounded, regular-file-only door reader as `load_bytes`, then decodes UTF-8. A FIFO, device, oversized file or link out of bounds is an error, never a hang. | 04 |
| `tessera/agent:open_documents:full-text-copy-per-call-and-render` | Render reads titles only. A tool call copies only the one document it names, and only the 64 KiB slice for list and read. | 03 |
| `tessera/links/refused-predicate-mode-bits-and-extension-only` | `checked_file_target` refuses a Finder alias (`NSURLIsAliasFileKey`, read through the resolved path) before the question and after it, like a symlink to a launching file. CFG-DEV-8 gains the rule. | 03 |
| `tessera/preferences/tab_settings-unclamped-config-TabSetting-size-soft-indent-repeat` | The tab width is clamped to 1…256 wherever it enters: config.xml `TabSetting`, the per-language `tabSettings`, and the width written to Zed's `tab_size`. Notepad++ only maps 0 and -1 to 4 (`Parameters.cpp:6428-6430`). The clamp is Tessera hardening, recorded in the preferences chapter. | 04 |
| `zed-buffer-settings/ensure_final_newline_on_save/modeline+editorconfig-outside-tessera-layers` | Tessera's settings set `modeline_lines: 0`, and a vendored `language` patch makes `merge_with_editorconfig` apply nothing (ledger row first). Notepad++ reads neither modelines nor `.editorconfig`. A save then runs no Zed format edit Tessera did not ask for. | 04 |

### Waves 2 and 3

| Record (fingerprint, shortened) | Decision | Ticket |
|---|---|---|
| `plugin_rpc/client:reply-bytes-unbounded-retained-while-writer-blocked` | The reply queue is bounded by bytes as well as count: once queued, unwritten reply bytes pass 64 MiB, the plugin is killed as unresponsive, the same path a full queue takes. ADR 0020 records the bound. | 02 |
| `plugin_rpc/folder:open_no_follow:fifo-open-blocks-import-on-ui-thread` | `open_no_follow` adds `O_NONBLOCK`, checks with `fstat` that the file is regular before reading, then clears `O_NONBLOCK`. A FIFO, socket or device is an import error, never a block. | 02 |
| `plugin_rpc/folder:read_tree:path-walk-follows-swapped-subfolder-link` | `read_tree` descends by descriptor, `openat(parent, name, O_DIRECTORY \| O_NOFOLLOW)`, the way Find in Files walks (04-search.md), so a subfolder swapped for a link after its listing is refused. | 02 |
| `tessera/plugins:host_call:no-rate-or-cost-budget-ui-thread-saturation` | `document_call` copies the text only for the methods that read it; selection and caret methods copy nothing. The host-call loop yields to the run loop after 8 ms of work and resumes on the next turn, so a pipelined stream can no longer hold the UI thread. ADR 0020 records the budget. | 02 |
| `tessera/highlight:paint_runs:per-run-objects-for-whole-buffer-lines-per-edit` | Adjacent style runs with the same paint merge into one run before they become objects, and the mixed-font refresh rebuilds only the edited rows' runs. Colours and fonts on screen stay identical (STYLE-PAINT-3). | 05 |
| `tessera/links:mark:whole-buffer-line-utf16-offset-table-per-scroll` | Notepad++ scans whole visible lines (`ScintillaEditView.cpp:2798-2810`, `Notepad_plus.cpp:3716-3718`), and Tessera keeps that range. The marks are cached per buffer version and visible line range, so a scroll inside the same lines recomputes nothing. A visible line longer than 64 KiB is scanned only within the viewport's columns plus 2 KiB each side, which is Tessera hardening. | 05 |
| `tessera/smart_highlight:paint:whole-document-occurrences-anchored-per-selection` | Like Notepad++, smart highlight searches only the visible lines, at most 400 (`SmartHighlighter.cpp:21, 36-39`), and searches again on scroll. The whole-document search goes. | 05 |
| `tessera/change_history:paint:whole-document-row-vectors-per-edit-ungated-by-large-file` | The change-history margin is computed for the visible rows only, as Scintilla paints margins (`scintilla/src/MarginView.cxx:280-308`), and is off in large-file mode. | 05 |
| `tessera/edge:paint:per-row-string-and-anchor-for-whole-buffer-per-edit` | Edge background mode marks only the visible rows, as Scintilla paints it (`scintilla/src/EditView.cxx:911`), and recomputes them on scroll and edit. | 05 |
| `tessera/marks:join_runs:linear-run-scan-per-deletion` | Stored mark runs stay sorted by start, and a deletion rejoins only the runs that touch the deleted range, found by binary search. | 05 |
| `tessera/print:in_utf16:rust-utf16-vs-nsstring-leading-bom-range-exception` | Print counts its ranges on the same `NSString` it styles, and clamps every range to that string's length before calling `addAttribute`. A leading U+FEFF prints as it does in the editor. | 05 |
| `tessera/print:paints:per-style-run-paint-vectors-and-attributes-unbounded` | Print merges adjacent runs with the same attributes before calling AppKit and builds the attributed string off the main thread. Only the print panel runs on the main thread. | 05 |
| `tessera/commands/path_completion:show:ui-thread-stat-readdir-of-document-chosen-path` | Path Completion lists the folder on a background task, with at most 4,096 entries and a 250 ms limit, and shows its menu when the list arrives; a FIFO or autofs path never blocks the UI. ADR 0021 records it. | 05 |
| `zed-editor/hover_links:find_file:cmd-hover-abs-path-stat-ungated-by-NoUrlFinder` | The vendored `editor` patch that installs `NoUrlFinder` also turns off `hover_links`' file lookup, so Cmd-hover never stats a path (03-editing.md: "Cmd-hover … take no link by Zed's rules"). On this Mac `/etc/auto_master` has `/net -hosts` commented out (observed 2026-11-28), so the network-contact claim does not hold by default; the fix closes the spec mismatch. | 03 |
| `zed-language-settings/tab_size/modeline+editorconfig-unclamped-editor-indent-spaces` | The same fix as the `ensure_final_newline_on_save` row: `modeline_lines: 0` and a `merge_with_editorconfig` that applies nothing, so neither can set `tab_size`. Tessera's own opt-in `.editorconfig` indent path keeps its 1…16 clamp (`inspect.rs:434`). Notepad++'s dialog refuses a width below 1 (`preferenceDlg.cpp:4495-4499`). | 04 |

### Wave 4

| Record (fingerprint, shortened) | Decision | Ticket |
|---|---|---|
| `tessera/keymap:internal-commands-remap-ungated-binds-open-default-viewer-on-active-document` | shortcuts.xml is T1 (`docs/spec/01-architecture.md:191-193`), so a shared or downloaded config can bind any key to Open in Default Viewer. The keymap stays Notepad++'s; the command closes the hole. `IDM_FILE_OPEN_DEFAULT_VIEWER` classifies the active document with the same predicate as `file://` links (`links::checked_file_target`: an application, a CFG-DEV-8 launching type, a folder, an executable file or a Finder alias) and refuses those with the links' alert instead of calling `open_with_system`; an ordinary document still opens in its default app. Notepad++ hands every path to `ShellExecute` (`NppCommands.cpp:297-302`); on macOS that runs a `.command` or an app, so Tessera differs, recorded in CFG-DEV-8. | 03 |

### Deferred coverage gap (not a record)

Run 2's final-clean critic named one unit that no budget was left to hunt: commands that a
shortcuts.xml remap can put on a common key and that reach outside the editor without a prompt
(Search on Internet with a config.xml custom engine, View Current File in a browser, Print Now,
Open in Terminal). There is no verified record, so 0.6.0 changes nothing here, and the Open in
Default Viewer fix (wave 4) stays at that one command. The unit is the first one for audit run 3,
which rules on whether the control belongs in the binding or in each command.

## Rules for every ticket

- Work on the ticket's own branch in its own worktree, cut from `feat/v0.6.0`. Build with
  `KACHE_DISABLED=1`, the pinned toolchain (AGENTS.md › Commands) and a ticket-local
  `CARGO_TARGET_DIR` under `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/notepad++_macos/`.
- Tests follow AGENTS.md: measure the guarded code with `cccc --no-cache --min 0`; add a test only
  for code above cognitive complexity 5 or code that contains a regular expression. Otherwise
  prove the change with existing tests and say which. Where a test is added, run it on the
  unfixed code first and record the red result.
- A vendored C/C++ change gets a `Tessera:` comment, a `docs/spec/portability-ledger.csv` row
  (5 columns), an updated `SHA256SUMS` line, and a passing `tests/vendored.rs`. A vendored Zed
  change gets its ledger row first, and its `vendor/zed/<crate>.patch` regenerated.
- The owning spec chapter or ADR gets the new rule in one or two sentences, with its Notepad++
  citation (`path:line` at `v8.9.9`) where behaviour is cited.
- No Notepad++ format, generated menu table or shortcut table changes.
