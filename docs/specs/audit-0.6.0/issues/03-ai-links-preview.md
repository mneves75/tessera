# 03 — AI panel, links and previews

Status: done (2026-11-29)
Type: security
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`crates/tessera/src/ai_panel.rs:proposal-diff-shows-format-characters-unencoded`,
`tessera/agent:open_documents:full-text-copy-per-call-and-render`,
`faw:context-menu-markdown-svg-preview-bypasses-link-gate-and-read-bounds`,
`tessera/links/refused-predicate-mode-bits-and-extension-only`,
`zed-editor/hover_links:find_file:cmd-hover-abs-path-stat-ungated-by-NoUrlFinder`,
`tessera/keymap:internal-commands-remap-ungated-binds-open-default-viewer-on-active-document`.

Files owned: `crates/tessera/src/{ai_panel.rs,agent.rs,links.rs,panels/folder_workspace.rs,cli_server.rs}`
(link marking in `links.rs` belongs to ticket 05), the `IDM_FILE_OPEN_DEFAULT_VIEWER` arm of
`commands/file.rs`, `vendor/zed/editor` with its ledger row, the
links (CFG-DEV-8) and AI chapters, and ADR 0021.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- Added tests were red before the change: `proposal_snippet` with U+3164, U+2800, U+034F and
  U+00A0; a Finder alias whose original is a `.command` file. The alias test sets the
  `com.apple.FinderInfo` alias flag, or creates the alias with `NSURL` bookmark APIs. It never
  runs Finder or `osascript`.
- Open in Default Viewer on a `.command` document, an executable file and an `.app` bundle path
  opens nothing (`cx.opened_url()`/the test platform's opened paths stay empty) and shows the
  links' refusal; on a `.txt` document it still opens. Red first for the `.command` case.
- The FAW context-menu test asserts that Markdown Preview and SVG Preview are absent.
- Cmd-hover over `/etc/hosts` in a test editor runs no file lookup: the vendored `hover_links`
  path returns before `find_file` (a test in the vendored crate or a counting `Fs`), red first.
- `rustup run 1.98.1 cargo test -p tessera` passes for `ai_panel`, `agent`, `links`,
  `folder_workspace` and `cli_server`. `cargo clippy -p tessera --all-targets -- -D warnings` is
  clean.

## Result

Branch `fix/a060-03`, `feat/v0.6.0` merged first with `--no-ff` (879d6531, no conflict).

### Records

| Record | Change |
|---|---|
| `ai_panel.rs:proposal-diff-shows-format-characters-unencoded` | `proposal_snippet` takes `editor::display_map::is_invisible` (`crates/tessera/src/ai_panel.rs:93`); the chat answer renders through it with a hidden-characters label (`:827-843`); Replace and Copy still use the raw answer. |
| `tessera/agent:open_documents:full-text-copy-per-call-and-render` | `agent::open_documents` returns titles and buffer handles, no text (`crates/tessera/src/agent.rs:161`); `agent::decide` (`:38`) copies only the named document, and a read only its 64 KiB slice (`text_for_range`). The cfg(test) twin of the policy is gone: the policy tests run the production `decide` over real buffers. |
| `faw:context-menu-markdown-svg-preview-bypasses-link-gate-and-read-bounds` | `vendor/zed/project_panel` drops both menu entries (`project_panel.rs:1209`, `:1222`, `.patch` regenerated); `REFUSED` gains `OpenMarkdownPreview` and `OpenSvgPreview` (`panels/folder_workspace.rs:37-38`). `cli_server`'s `run` builds no Zed action by name (only `IDM_*` through `menus::zed_action`), so the previews were already out of reach; the test now asserts the four preview names are refused (`cli_server.rs:1036-1051`). |
| `tessera/links/refused-predicate-mode-bits-and-extension-only` | `links::checked_file_path` refuses a Finder alias (`NSURLIsAliasFileKey` on the resolved path, failing closed) (`links.rs:372-405`, `is_finder_alias` `:425`); `double_click` runs it off the UI thread before the question and again after Open (`:168`). |
| `zed-editor/hover_links:find_file:cmd-hover-abs-path-stat-ungated-by-NoUrlFinder` | `find_file` returns `None` while `NoUrlFinder` is set, before any stat (`vendor/zed/editor/src/hover_links.rs:955-957`); `editor.patch` and the ledger row updated. |
| `tessera/keymap:internal-commands-remap-ungated-binds-open-default-viewer-on-active-document` | `IDM_FILE_OPEN_DEFAULT_VIEWER` goes through `open_default_viewer_with` (`commands/file.rs:65-69`, `:108-137`), which classifies with `links::checked_file_path` and refuses with the links' alert (`links::show_refusal_path`). |
| FINDINGS-rpc §4 PI-STALE-EXITED (added by the coordinator) | A failed dispatch calls `shutdown_client` (`ai_panel.rs:312`): the old pi's events go with it, and its drop leaves the main thread. |
| FINDINGS-rpc §6 PI-STOP-NO-ESCALATION (added by the coordinator) | `stop` arms a `STOP_GRACE` (3 s) deadline that shuts pi down if the run has not ended (`ai_panel.rs:504-538`, `STOP_GRACE` `:607`); a later Stop keeps it, and the request's end (`:422`) or a new request (`:304`) cancels it. |

### Red / green

Each added test was run with its fix hunk reverted (`red1`: 10 failed, 1 passed; `hoverred`), then on
the final tree (`green`).

| Test | Red (fix reverted) | Green |
|---|---|---|
| `ai_panel::tests::proposal_snippets_flag_fillers_invisible_marks_and_non_ascii_spaces` | `<U+3164>` left unencoded (old general-category predicate) | ok |
| `ai_panel::tests::chat_answer_encodes_hidden_characters_and_replaces_byte_exact` | U+3164, U+2800, U+034F, U+00A0 shown raw | ok |
| `links::tests::file_links_to_finder_aliases_are_refused` (alias to a `.command`, NSURL bookmark) | "Finder alias must be refused" | ok |
| `links::tests::a_finder_alias_link_is_refused_before_and_after_confirmation` | "Open this link?" instead of the refusal | ok |
| `commands::file::tests::default_viewer_refuses_command_document` | reached `open_with_system` (the test platform panics: not implemented) | ok |
| `commands::file::tests::default_viewer_refuses_executable_and_app_bundle_and_opens_txt` | same; the `.txt` case is the positive control | ok |
| `panels::folder_workspace::tests::the_context_menu_omits_markdown_and_svg_preview` | "MENU_ITEM-Open SVG Preview must not be offered"; the Markdown assertion was shown red only in the review follow-up below | ok |
| `links::tests::cmd_hover_over_abs_path_runs_no_file_lookup` (counting `FakeFs`) | `metadata` calls 24 against 23: Cmd-hover looked the path up | ok |
| `ai_panel::tests::a_failed_pi_late_exit_leaves_the_next_start_alone` | the old pi set "pi stopped (exit code 0)." over "Starting pi…" | ok |
| `ai_panel::tests::stop_shuts_down_a_pi_that_does_not_settle` | "Stop never ended the run" | ok |
| `cli_server::tests::run_performs_menu_commands_and_refuses_the_rest` | not reproduced: passed, since `run` never built a Zed action by name; kept as a regression guard | ok |

The chat test proves the encoding and the byte-exact Replace; that the panel renders the answer
through `proposal_snippet` is now asserted on the drawn panel (review follow-up below). The hover test hovers a long
absolute path (`/elsewhere/…/hosts`) rather than `/etc/hosts`, so the pointer lands on it. The agent
policy tests (`agent::tests`, four) now run the production `decide` over real buffers.

### Commands

Run with kache bypassed (`KACHE_DISABLED=1`; round 2 also with no compiler wrapper and the
system `cc`), the pinned 1.98.1 toolchain and
`CARGO_TARGET_DIR=~/Library/Developer/Tessera/cargo-target-a060-03`:

- `rustup run 1.98.1 cargo test -p tessera -- ai_panel agent links folder_workspace cli_server file`:
  268 passed, 0 failed (799 filtered out), after review round 2. The hover test is the vendored `hover_links` proof,
  since vendored crates carry no dev-dependencies (ADR 0016).
- `rustup run 1.98.1 cargo clippy -p tessera --all-targets -- -D warnings`: clean.
- `rustup run 1.98.1 cargo fmt --all -- --check`: clean.
- `python3 -I tools/vendor_zed.py --check`: exit 0, all nine vendored crates match.

### Review follow-up (2026-11-29)

An independent review (gpt-6.2-sol, `84fdd2b9..6ac86d5a`) found five issues; each is fixed.

| Finding | Change | Red (fix reverted) | Green |
|---|---|---|---|
| P2: every Stop replaced the deadline, so repeated Stops put the shutdown off | `stop` arms the timer only when none is pending (`ai_panel.rs:510`); the request's end clears it (`:422`). Test `a_second_stop_keeps_the_first_deadline` (Stops 2 s apart, run over 3.1 s after the first) | "the second Stop put the deadline off" | ok |
| P2: Open in Default Viewer and the pre-question link check stat the path on the UI thread | `open_default_viewer_with` classifies on the background executor and opens or alerts back on the window (`commands/file.rs:108-137`); `double_click` checks a file link off the UI thread before the question too (`links.rs:168`). The default-viewer tests assert nothing happened before the executor runs; test `a_file_link_is_checked_off_the_ui_thread` calls `double_click` directly, since `simulate_event` parks the executor | "the path was classified on the UI thread" (both default-viewer tests); "the link's path was checked on the UI thread" | ok |
| P3: a failed alias lookup said "Finder alias" | `is_finder_alias` returns `None` when Foundation cannot say, refused as `links::UNVERIFIED` (`links.rs:395-408`) | no test: no seam makes Foundation fail on a resolved path | (existing alias tests ok) |
| P3: the chat test called `proposal_snippet` itself | The answer view and its warning carry `debug_selector`s (`ai_panel.rs:833`, `:838`); the test draws a panel and asserts the encoded text and the warning | render reverted to the raw answer: "the panel shows the answer with its hidden characters encoded" | ok |
| P3: the Markdown assertion was never shown red | Relisting only Markdown passed: the test's language registry has no Markdown, so Zed never offered the entry (the app registers it through `languages::init`). The test now registers Markdown (`folder_workspace.rs:1806`) | only Markdown relisted: "MENU_ITEM-Open Markdown Preview must not be offered"; only SVG relisted: "MENU_ITEM-Open SVG Preview must not be offered" | ok |

`docs/adr/0012-pi-over-rpc.md` and CFG-DEV-8 (`docs/spec/03-editing.md`) describe the new behavior.

### Review round 2 (2026-11-29)

The re-review (`6ac86d5a..d9ce43a0`) found four issues; the coordinator accepted three.

| Finding | Change | Red (fix reverted) | Green |
|---|---|---|---|
| P2: Open in Default Viewer reported to the window, so a workspace replaced during the check still got the open or the alert | The command keeps its workspace (`commands/file.rs:119`) and uses the answer only while `links::still_shown` holds (`:128`; `links.rs:227`). Test `default_viewer_drops_a_result_its_workspace_no_longer_shows` replaces the workspace before the check is back, for a `.txt` (open) and a `.command` (alert) | "plain.txt: opened for a workspace the window no longer shows" | ok |
| P3: a file link's answers outlived its editor and workspace | `double_click` keeps the editor's workspace (`links.rs:172`) and checks the editor and that workspace before the refusal (`:184`), before the Open question (`:191`) and before opening after the second check (`:216`). Test `a_file_link_result_is_dropped_when_its_workspace_is_replaced`: replaced before the first check, then while Open is asked | first check: "a refusal reached the workspace that replaced the one that asked"; with only the last guard removed: "the link opened for a workspace the window no longer shows" (`file:///…/plain.txt` opened) | ok |
| P3: the selectors sit on the wrapper divs, not the drawn text | Not changed. GPUI's test context reads element bounds by selector (`debug_bounds`) and nothing of the painted text, so the test cannot see which string the child draws; the selectors are the seam that exists | — | — |
| P3: the tests do not tell the background executor from a queued foreground task | Rejected by the coordinator: the GPUI test executor runs every task on one thread, so the "off the UI thread" tests prove only that the check waits for the executor, not which thread runs it | — | — |

The replacement in both tests is `MultiWorkspace::activate` with a new `Workspace` over the same
project and `AppState` (`links::tests::replace_workspace`), as opening a folder in the window can do.

### Notepad++ differences

- Open in Default Viewer: Notepad++ hands every path to `ShellExecute`
  (`PowerEditor/src/NppCommands.cpp:297-302` at v8.9.9); Tessera refuses an application, a
  launching type, a folder, an executable or a Finder alias, recorded in CFG-DEV-8
  (`docs/spec/03-editing.md`).
- A Finder alias link: Notepad++ opens a clicked link through `ShellExecute`
  (`PowerEditor/src/NppNotification.cpp:426` at v8.9.9); Tessera refuses an alias, CFG-DEV-8.
- Previews, the AI panel and Cmd-hover have no Notepad++ counterpart.
