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

Wave-2 records are added to this table when their validation finishes.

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
