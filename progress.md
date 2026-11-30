# Progress — Tessera on Rust and Zed

## 0.7.0 — Agents Notes and ACP agents (2026-11-30)

- Plan, map and tickets: [docs/specs/agentnotes/](docs/specs/agentnotes/plan.md); decision in
  [ADR 0022](docs/adr/0022-acp-agents.md); boundaries, proofs and residuals in
  [docs/SECURITY.md](docs/SECURITY.md).
- New crates: `agentnotes`, `agent_panel`, `run_workspace`, `notes_core`, `tessera_features`;
  `safe_save` gains its Linux backend and returns `Saved` with `unsynced`.
- Each fix from the R6–R11 verification landed red first on a `wip/an-*-red` branch: the
  re-import exclusion on Desfazer, the agent's reach on `PATH`, Tessera's unoffered changes, and
  the trash by name. The gate results and the verification lines are in the release report.
- Known gaps against R6, R9 and R11 are listed under 0.7.0 in [CHANGELOG.md](CHANGELOG.md).
- U10 (retire `pi_rpc`) is parked: pi has no permission gate for commands (residual 3).

## 0.6.0 — speed, security audit run 2, live verification (2026-11-29)

- Plan and tickets: [docs/specs/release-0.6.0/spec.md](docs/specs/release-0.6.0/spec.md).
- Perf harness round 2 (lag probe behind `perf-probe`, instruction counts, interleaved A/B) and
  hill-climb C1: Lexilla's mirror on Scintilla's gap buffer (−94.6 % instructions per mid-file
  edit at 50 MiB) and the word-completion scan (−90.2 %). Results in
  [docs/specs/perf-hillclimb/spec.md](docs/specs/perf-hillclimb/spec.md).
- Security audit run 2: every record fixed in tickets 01–05 of
  [docs/specs/audit-0.6.0/](docs/specs/audit-0.6.0/spec.md), each reviewed on the other model.
- Live menu sweep harness `tools/sweep/` with recipes for all 480 commands.
- Liquid Glass theme fork: 52 system colors rechecked against Apple's HIG (outside this repo).

## 0.5.0 — BBEdit-inspired macOS power-editor features (2026-11-24)

- Authored normative spec [docs/specs/bbedit-features/spec.md](docs/specs/bbedit-features/spec.md)
  covering 13 BBEdit 16.1-inspired macOS features under Option A menu placement (`Tools › Tessera`
  plus `Command Palette…` `⌥⌘P` and `Open File by Name…` `⌘⇧O` in the `Tessera` menu), keeping
  Notepad++'s `MAIN_MENU` (478/480), `shortcut_table.rs`, and XML formats untouched.
- Implemented pure engines in `npp_core::{text_tools, inspect}`, expanded `shortcuts_text` +
  `TesseraIntents.appex` (8 intents) and `FrontDocumentIntents` + `shortcuts_host.rs` (3 intents),
  added `tessera results`, `tessera find`, and `tessera diff` in `tessera_cli` + `tessera.1`, and
  wired all 34 actions, modals, `NSSpellChecker`, Highlight Patterns (`0600` settings door),
  bounded Diff/Compare, Unix Text Filters, `.gz`/`.bz2` read-only viewing, auto-soft-wrap, and
  opt-in indent-only `.editorconfig` in `crates/tessera`.
- Ran independent cross-model `code-review` (Standards + Spec via Codex `gpt-6.2-sol`) plus a
  read-only `improve` audit on `main...917942e2`; fixed every Blocker, Important, and Minor finding
  (async `Editor::new_in_workspace` + clean read-only previews, `shortcuts_host.rs` borrow & CRLF
  view offsets, `Applied::of_edits` EOL preservation, caret-inserting paste, captured buffer/version
  Unix filter guard + process-group `killpg` + login-shell `PATH`, `NSSpellChecker` `wrap=false`,
  `clear_background_highlights` + tracked layers, modal `EditorEvent::BufferEdited` subscriptions,
  UI-thread-free `results::show_diagnostics` with caller `cwd`, RFC 4180 multiline CSV, total-order
  numeric sort, UTF-8 char-boundary styled exports, multi-member `.gz`/`.bz2`, and 4 MiB Hex Dump
  output cap).
- Audited all new tests with `cccc --no-cache --min 0` and `mneves-prune-tests`: all new tests
  guard functions with cognitive complexity > 5 or regex; 0 tests on `cog <= 5` non-regex code.
- Ran independent cross-model `mneves-security` production gate and `mneves-verify` via Codex
  (`gpt-6.2-sol`) on `ca11c663`; resolved the High saved-filter TOCTOU/shell-handoff finding
  (saved Text Filters now verify ownership and non-group/world-writable permissions on the settings
  root, `Text Filters/` dir, and script, read bytes via the bound settings door `O_NOFOLLOW_ANY`,
  and execute a private `0700` `O_CREAT|O_EXCL|O_NOFOLLOW` snapshot directly without `/bin/sh`)
  along with all Medium/minor findings (8 MiB `hex_bytes` decode cap, `O_NONBLOCK` on bounded CLI
  and `.editorconfig` reads, `escape_list_name` on `tessera find` output, `10,000`-hit diagnostic
  cap + `Arc<PathBuf>` targets, immediate process-group kill on Unix filter stdout overflow, 1 MiB
  pre-encode Hex Dump cap, `10,000`-entry Open File traversal cap, proper `*` vs `**` `.editorconfig`
  glob matching, non-whitespace `ProcessLines` validation, and `tessera.1` `-w` scope note).
- Bumped workspace version to `0.5.0`, updated `CHANGELOG.md`, `README.md`, `AGENTS.md`, and spec
  chapters; ready for clean `./init.sh --app --archive --advisories`, final `mneves-security` gate,
  and final cross-model `mneves-verify`.

## Remaining macOS behavior

The command table and the macOS integration chapter govern this follow-up. Internet Explorer
and WinGUp are Windows dispositions under the existing compatibility contract. The native work
includes the Document Map peek, toolbar overflow, Finder file Service, Find pasteboard and
Use Selection for Find, Preferences search, and document direction. The source also has
native Open and Save As encoding controls, Shortcuts transformations, save confirmations,
and discarded untitled recovery. Acceptance on the new signed bundle is pending.

- The source-blind resumption on the unchanged signed build 1419 reproduced the setup with an
  unsaved query and confirmed its unchanged disk hash. CUA Driver refused input after macOS
  locked, before the scoped search ran. The verifier closed the fixture process and removed
  its temporary profile. A fresh attempt on the same bundle passed Extended Find in Files.
  It found one match in the dirty buffer in scope, opened that buffer on double-click, and
  selected all nine characters. Both files retained their original hashes.
- The first focused integration run passed both AppKit Service tests, the dirty-buffer
  Document Map preview, the single-window Find pasteboard path, and session direction
  round-tripping. The toolbar regression showed that choosing Word Wrap in the chevron could
  leave the editor unchanged. The correction uses the context menu's focus-aware command path.
- The Find review found that changing the query from another workspace could leave the
  floating Replace panel targeting the old window. The correction updates the workspace and
  query together. A cross-window case was added to the existing interaction regression.
- Preferences search passed with French control names, a Tessera label, clearing and restoring
  the selected page, and a long query with no results. The lossy-save regression reproduced an
  earlier approval taking effect after an edit, so the next Save did not ask again.
- The follow-up save run passed the stale-approval and tab-switch regression, Save All, and
  Preferences search. A separate Close All check reached the expected failure: no rescued text
  after No to all. That failure establishes the baseline for discarded-untitled recovery.
- The signed Shortcuts extension exports Sort Lines and Replace All in Text. Both Swift action
  methods ran against the shared Rust operations. Shortcuts registration awaits the next
  installed candidate.
- The integration build linked the front-document Shortcuts object. Explicit Open passed its
  concurrent encoding and dirty-tab checks. The right-to-left row test passed with Core Text,
  and the coverage generator found 477 commands. Restoring direction reset the session's
  scroll position, and independent review found gaps in wrap widths and vertical caret affinity.
- The external-edit Save regression confirmed the baseline overwrites after Keep without asking
  for approval of the current disk revision.
- The rescue regression passed after its expected failure. Cancel kept both untitled tabs and
  wrote nothing, while No to all kept one exact UTF-8 rescue per tab. The related close and
  Preferences checks also passed with the foreground Shortcuts bridge compiled and linked.
- The bound writer's new regression reproduced a later in-place edit being credited as
  Tessera's own write. Capturing the staged file's revision before publication fixed it.
  All 111 writer tests passed with pinned Rust.
- Text direction lands in three steps. Session direction and locale defaults precede native
  glyph and caret geometry, followed by editor integration and the two View commands.
- The combined run passed all 13 focused cases after two save-path corrections. Worktree
  discovery no longer follows a document into a private staging directory during a swap.
  The Save As panel authorizes one publication, and Tessera owns the disk question for its
  documents. The run also covered dirty-tab reuse with explicit decoding, RTL geometry and
  session restoration, external changes, recovery, menu coverage and localized settings search.
- The focused test-pruning review removed `every_reason_names_a_missing_command` with its
  retired RTL/LTR reason list. `every_missing_row_has_a_reason` and `coverage_doc_is_current`
  cover the live reasons and generated menu table. The save, open and RTL cases retain
  distinct acceptance checks. `cccc` scored the exercised pane save path 60, the bound save
  path 27, rename handling 13 and the panel transaction 6.
- Independent review found the reload watcher could treat an edit immediately after save
  publication as already seen. The app check reproduced the missing reload prompt. The writer
  now supplies the revision to the watcher. A controlled same-inode edit during the swap also
  proved restoration of the external text. All 112 writer tests passed. Removing only the
  post-swap revision comparison reproduced that regression. The final focused run passed
  16 checks, including the restored reload prompt and the remaining macro restrictions.
- The full app run exposed two stale Save As test seams, missing entries in the dialogue
  inventory and two tests that assumed asynchronous disk operations had finished. The
  tests now await the applicable operation and exercise the active picker. All seven
  focused reruns passed. The non-GUI workspace passed 855 checks with two ignored.
- The private-install review found an unlogged Shortcuts export. Both foreground actions
  now record action, source, authentication boundary and success in the macOS unified log.
  Swift typechecking passed. The updated privacy inventory describes that receipt and
  publication to the shared Find pasteboard. A live receipt and owner disposition remain
  part of release acceptance. This Mac reports FileVault on and an immediate lock delay.
- Commit `8b50b78b` passed 998 app checks with four ignored, plus three serial filesystem
  ordering checks and 855 non-GUI workspace checks with two ignored. All eight archived Swift
  checks passed, including 390 tests. An optimized build exposed a test-only method needed
  by named saves. The method is now available to the app build. The stock native lexer tests
  exposed invalid lookups in BASIC, Caml and Hollywood and numeric overflow in Erlang under
  UndefinedBehaviorSanitizer. uchardet's detect tests exposed state values outside the
  `nsSMState` enum. Independent review found the first Erlang correction changed styles for
  radix prefixes that wrap, such as `4294967298#1`. The final correction keeps that wraparound
  in unsigned arithmetic, and a regression test fails against the earlier cap. Every Lexilla,
  Boost regex and uchardet test passes under AddressSanitizer and UndefinedBehaviorSanitizer:
  45 passed, one ignored, no sanitizer reports. The sanitizer run is not part of `init.sh`.
- Commit `bf6b6c25` passed all 19 `init.sh --app --archive --advisories` checks. The workspace
  passed 1,859 tests, including three serial ordering checks, with six ignored; the archived
  Swift build passed 390 tests. Candidate 0.4.1 build 1432 has executable SHA-256
  `2de46cc6…015613e`. The first independent acceptance run found the console locked. The
  bundled CLI row passed: open, list, buffer reads, wait, refusals and no network descriptors.
  The other twelve rows are BLOCKED until an unlocked rerun. Finder and Shortcuts also need the
  owner to decide whether the candidate's extensions may replace the installed 0.4.0 ones. The portability ledger records the corrections and their
  upstream provenance.
- Full repository hardening and code review (`028475e9..da0a4c26`) landed font-name quote
  stripping and CoreText face/weight resolution (`"'Geist Mono Semibold'"` -> `GeistMono-SemiBold`),
  syntax-token weight preservation, UDL Styler font/size controls, 45+ wired Preferences controls
  (including `snapshotBackupTiming` in seconds and real `english.xml` IDs), Windows dialog
  multi-select/copy conveniences, atomic pre-remove dirty/version/format close/quit rechecks with
  ref-counted deferred `ClosingOnQuit` and `Quitting`/`ClosingWindows` guards (proved in Z3 5.4.1
  across 11 SMT obligations + 3,429 explicit BFS states + 6/6 negative controls), document-first
  symlink-safe backups with rollback on swap failure, request-bound twin-window reloads, Save As
  format-epoch guards, off-UI-thread Replace in Files with Save As rebind scope revalidation, CLI
  symlink fork-bomb and read-deadline hardening, Quick Look 64 MiB / 10,000-entry caps, scrollable
  full-diff inspection for truncated AI proposals, `0600` private writes for `config.xml` and
  `shortcuts.xml`, C++ UB/bounds fixes (`BoostRegExSearch.cxx`, `UniConversion.cxx`, `bridge.cxx`),
  and test pruning (`mneves-prune-tests`, 16 low-complexity `cccc <= 5` tests removed).
- Native sanitizers (ASan+UBSan on `lexilla`, `npp_regex`, `uchardet`, `task-432`) passed 46 tests
  with 1 ignored and 0 sanitizer reports. Independent cross-model adversarial review (Codex
  GPT-6.2 Sol) surfaced 9 findings (1 High, 5 Medium, 3 Low), all fixed and verified; two-axis
  Standards+Spec code review surfaced 5 Spec fixes and 16 test-prune candidates, all resolved.
- Commit `da0a4c26` (tree `031ab67a`) passed all 19 `./init.sh --app --archive --advisories` checks
  (build **1445**, `init-0401-v3/app/Tessera.app`, `tessera` SHA-256 `037caaec…c66c7d`,
  `tessera-cli` SHA-256 `7b8c277a…5208da0`, `codesign --verify --deep --strict` valid). Fresh
  online RustSec scan (`52384ab5`, 1,563 advisories across 1,144 dependencies) passed with 0
  unignored vulnerabilities and 14 allowed warnings. Host reports `FileVault is On.`
- Fresh source-blind independent native acceptance of build 1445 (Codex GPT-6, `.scratch/verify-0401-1445/evidence/`)
  returned **0 FAIL**: **4 PASS** (Toolbar, Native file panels, Untitled recovery with byte-exact
  `cmp`/`xxd`, Bundled CLI including 247-sample symlink fork-bomb check and `lsof` zero-IP check)
  and **10 BLOCKED** (with direct live visual confirmation that `stylers.xml` with
  `fontName="'Geist Mono Semibold'"` loaded cleanly, Style Configurator showed `Geist Mono SemiBold`
  at size 16, and the editor rendered the heavier face; remaining rows blocked by background GUI
  driver focus/hover limits and shared bundle ID with installed 0.4.0 for Finder/Shortcuts).
- Exact-commit `mneves-security` Deploy Gate (`.scratch/security-gate/da0a4c26800416a989c4e67132165b4069b1004c/production.md`)
  confirmed 0 Critical/High vulnerabilities and resolved Quick Look caps; production verdict remains
  **BLOCK** pending owner named waivers / release sign-offs (`SEC-11`, `SEC-12`, `SEC-16`,
  `SEC-17`, `SEC-18`, `SEC-20`, `SEC-21`, `SEC-23`) and full interactive acceptance of remaining
  blocked rows.

## Toolbar and appearance follow-up

- The icon-only toolbar passed seven focused tests and an independent native check of all
  32 icons, accessibility labels, New and Zoom In.
- A 700 × 500 regression caught the clipped Style Configurator and passed with the bounded
  dialog. The native dark window showed its title, lists, fields, and footer.
- The Preferences regression confirmed that Light mode, Dark mode, and Follow macOS apply
  immediately and persist through the settings door.

### Style Configurator acceptance

- Settings opens a single Style Configurator. Its lists and properties scroll within a
  compact window in Light and Dark Mode, while Save & Close and Cancel remain available.
- Choose Font and the color swatches open the AppKit Fonts and Colors panels. Editing the
  face, size, traits or color previews it in the appropriate editor text. Cancel restores the
  saved style. Save & Close persists the edit across a new launch.
- The current appearance follows macOS by default. Explicit Light and Dark settings use the
  corresponding One palette until the user applies an XML color override or a named theme.
  A theme switch with pending edits can save, discard or cancel. Opening a linked Preferences
  page leaves pending style edits available when returning.
- Default extensions and keywords are readable, and the user keyword box allows multiple
  lines. When the selected-text foreground preference is off, the corresponding color
  control cannot write a foreground value.

### Appearance test review

- The focused baseline passed eight checks covering appearance, style persistence, typography,
  zoom, and wrapping. `cccc` 1.8.0 scored the exercised font-action body 8, theme transition 7,
  and theme application 7.
- Kept the inherited-traits regression, the Cancel-at-clamp regression, and the dirty theme
  switch regression. They cover separate user actions. The existing rendering tests cover the
  resulting font family, geometry, and colors. The settings tests inspect persisted defaults.
- Native smoke testing opened AppKit Fonts and Colors, applied Courier New and Bold with a
  foreground change, and read the result in the saved DarkModeDefault XML. The Line number
  margin link opened Margins/Border/Edge and Done returned to the selected style.
- The Zed source review found separate paint and keyboard-motion line layouts. Both now take
  the font family from the highlighted run. Mixed point sizes still require size-aware wrapping,
  Scintilla's max-ascent baseline, and pixel tab stops.
- Zed 1.29.3 still carries a single size per line through shaping and caching.
  [Zed's line layout and FontRun](https://github.com/zed-industries/zed/blob/v1.29.3/crates/gpui/src/text_system/line_layout.rs#L721-L738).
  A Core Text probe on this Mac shaped four Menlo glyphs. Changing the last two from
  12 pt to 24 pt moved the rightmost caret from 28.90 to 43.35 pt and increased the line's
  ascent from 11.14 to 22.28 pt. Mixed sizes need shared metrics for paint, caret movement,
  and wrapping.
- The 0.4.1 build 1401 candidate at `9d1bdaf2` passed all 18 automated checks across the
  initial run and retries. The workspace rerun passed 1,840 tests with six ignored, plus the
  separate save-ordering check. The initial run stopped in `pi_rpc`'s client tests. Those passed
  in isolation, and the workspace rerun passed with six test threads. The two vendor checks
  passed under Python 3.15.2. The initial PATH selected an interpreter without `tomllib`.
- Independent native verification of build 1401 passed five of six criteria. Meadow's dark-mode
  dialog hex text was black on `#2F343E`, giving 1.68:1 contrast. Transparent editor inputs now use
  the interface palette for text, the caret and selection.
- Build 1403 at `5be2f591` passed all 18 checks in one `./init.sh --app --archive` run, including
  the release bundle's signature and resource checks. [Automated proof](tests.json)
- The fresh source-blind recheck of build 1403 measured 9.37:1 contrast for Meadow's hex fields,
  and passed named-theme persistence, linked Preferences, C++ controls, and toolbar checks.
  macOS locked before the verifier could finish compact Style scrolling and repeat the full
  native Fonts and Colors interactions. Build 1401 passed both native picker interactions.

### Zed defaults and performance review

- The installed Zed 1.29.3 and Tessera's pin at 1.28.1 ship byte-identical One Light and One Dark
  theme assets. Both follow the system by default. Both use the bundled .ZedMono (Lilex) at
  15 px in the editor and .ZedSans (IBM Plex Sans) at 16 px in the interface.
  [Zed 1.29.3 defaults](https://github.com/zed-industries/zed/blob/v1.29.3/assets/settings/default.json).
- Tessera selects One Light or One Dark for uncustomized editor palettes. Named Notepad++
  themes and customized XML colors retain their own palettes. Typography changes preserve
  the palette. Lexilla still paints language tokens and controls large-file styling.
- The [Zed tag comparison](https://github.com/zed-industries/zed/compare/v1.28.1...v1.29.3)
  listed 94 commits and 267 changed files. The review covered editor rendering, buffer storage,
  grammar processing, search, filesystem access, startup, and theme assets. Tessera already
  uses the pinned Zed rope, display map, text layout cache, Metal renderer, and background
  grammar parser. The newer GPUI changes include [frame-time text work](https://github.com/zed-industries/zed/pull/66722),
  [shared shaped-line text](https://github.com/zed-industries/zed/pull/66682), and
  [focus traversal](https://github.com/zed-industries/zed/pull/66721). Those changes remain
  upstream of Tessera's pinned crates. No runtime speedup has been measured.
- Normal and Extended Find in Files and Find in Projects now search open documents on the
  folder worker. The invocation captures Zed's immutable ropes and current line-ending
  formats. Only matching file identities materialize their text. The result keeps the open
  document's navigation target even when a link supplies the displayed path. Regex still uses
  the editor's cached engine so the first empty match respects prior search state.
- The same 19 Find in Files and Find in Projects checks passed before and after. They cover
  unsaved text, disk fallback based on settings, lookup by path aliases, decoding, and Replace's
  write boundaries. The two snapshot methods each scored 0 in `cccc` 1.8.0. Review kept the
  existing behavior checks. No timing comparison has been run.
- An independent verifier passed all four search criteria and reran the patched binary's 19
  focused tests. Build 1406 from `c95cf9b6` passed all 17 checks in `./init.sh --app`, and the
  bundle passed strict signature verification. A fresh source-blind verifier captured the
  isolated app window, and macOS refused the first targeted input with `screen_locked`.
  That first run blocked all seven native checks. The archived Swift source is identical to the
  version checked with build 1403. [Verification records](tests.json)
- Independent CLI verification of signed build 1406 passed opening and reading a UTF-8 path
  with spaces, waiting for a document to close, and refusing closed-file reads and Save.
  The fixtures kept their content hashes and modification times. The CLI accepted a goto
  command and exposes no caret position for checking the resulting location.
- The unlocked native run of signed build 1406 passed Fonts, Colors, named theme persistence,
  linked Preferences, toolbar accessibility, and dirty-buffer search. Double-click reached the
  dirty result in both modes, as Notepad++ opens results
  (`FindReplaceDlg.cpp:583–597`). At 720 × 470, both C++ keyword boxes collapsed to horizontal
  rules. Their regular-size layout showed the default list and the typed user keyword.
- The compact layout regression now checks both keyword boxes at 720 × 470. The properties
  scroll area gives its content its natural height. The focused regression passed.
- The mixed-size regression uses macOS Core Text through GPUI. Before the fix, doubling the
  C++ keyword's configured size left its caret span at 54.18 px. After the fix, the larger
  keyword increased that span, the suffix retained its width, and a size-only change added
  a wrap. Restoring the original size removed the wrap.
- Configured row metrics and lexical text ranges publish with the wrap snapshot. A source
  review checked empty styles, wrap cancellation, and geometry consistency during a size
  change. Tabs still expand to Zed's space count, and reordered glyphs use sized character
  advances in the wrapping fallback.
- The focused test-pruning pass kept the compact and mixed-size assertions. They exercise
  separate user paths and both reproduced the earlier failures. `cccc` 1.8.0 measured
  the compact renderer at 13, row layout at 10, and wrap update at 67.
- The workspace run at `48ec2321` stopped after 1,799 tests passed, one failed, and six
  were ignored. The retained log identified the User Defined Language Styler regression.
  The existing test also failed alone before the fix and passed afterward. The highlight
  query now reads the same published lexer snapshot as the renderer, including an empty
  snapshot that supersedes old highlights. All 10 vendoring tests passed.
- The workspace rerun at `02d07dbc` passed 1,841 tests with six ignored. An independent source
  review confirmed the published style lookup and unchanged bracket and link highlights.
- Mixed-size wrap snapshots carry physical-line tab widths for wrapping, painting, pointer hits,
  and caret motion. The review caught mismatches with Arabic shaping, visible control labels, and
  the Document Map scale. The correction keeps measurement consistent at those boundaries and
  bounds the extra shaping work on lines over 16 KiB of expanded display bytes.
- Build 1418's combined tree passed the two focused Core Text and UDL regressions and all ten
  vendoring tests. Clippy rejected three unlabelled test-fixture assertions. The next candidate
  gives each fixture assertion an explicit failure message.
- Build 1419 at `3f813c01` passed all 18 checks in `./init.sh --app --archive`. The separate
  save-ordering check passed. The workspace counted 1,841 tests passed and six ignored. The
  archived Swift suite passed 390 tests. The final bundle and CLI passed strict signature
  verification, and all 19 Find in Files tests passed again on the exact candidate's test binary.
- In the test-pruning review, the compact dialogs, theme transitions, font geometry, UDL, and
  search checks each covered distinct behavior. The review kept them.
- The independent verifier drove signed build 1419 through native Fonts and Colors, the compact
  Style Configurator, themes and Preferences, the icon toolbar, mixed-size font and tab
  geometry, and the bundled CLI. Normal Find in Files opened the correct dirty buffer on
  double-click. The subsequent source-blind run completed the Extended case on the same
  signed build. All nine native criteria passed across the runs.
- The independent security review found no confirmed Critical or High issue. The candidate's
  production gate blocks on seven exact-release controls. Earlier waivers apply to 0.4.0.
  Build 1419 is the verified package for the appearance and search follow-up. The installed
  app is 0.4.0 build 1398. The remaining macOS work requires a new package.

Branch `feat/rust-zed`. Spec: [docs/specs/rust-zed/spec.md](docs/specs/rust-zed/spec.md);
tickets: [docs/specs/rust-zed/issues/](docs/specs/rust-zed/issues/).
The Swift build's own progress log was `archive/swift/progress.md` (removed in 0.6.0; see tag `v0.5.0`).

## What this run ships

M0 of the Rust app as 0.3.0: Zed's editor and workspace in our own binary, the Notepad++ menu bar
(full, M0 commands wired), save through the atomic bound writer, the AI panel on pi, no
unrequested network. Not this run: M1 onward (encodings and line-ending gaps, session.xml,
search syntax, styles, macros, plugins), re-planned in `docs/spec/15-roadmap.md`.

## Recorded conflict

AGENTS.md says merging to `main` is the owner's; the run template pre-approves merging after
verification. The owner's explicit task wins (global precedence), so this run merges after
verification passes, and AGENTS.md keeps its rule for runs that do not say otherwise.

The global big-change rule names the `reviewer` agent, which runs on Opus; AGENTS.md says the
model that built a change never reviews it, and Opus built this branch (workers and main session).
The project rule wins: the crossed review runs on Codex (GPT-6.1 Sol through `codex-auto`) with the
`reviewer` agent's brief (write and run tests from the requirements, leave app code alone). If no
Codex account can run, Fable 5.2 at high takes the seat and the error is recorded here.

## Plan and acceptance

| # | Task | Acceptance | State |
|---|---|---|---|
| 1 | Archive the Swift app under `archive/swift/` | `archive/swift/init.sh` green from there (390 tests) | done (46e22c8, c86810a) |
| 2 | Spikes E1 (Zed as library), E2 (encodings, regex), pi RPC negative control | numbers in ADR 0011, 0013; 0 tool events in ADR 0012 | done |
| 3 | ADRs 0011–0013, superseded marks on 0001–0005, 0007–0009 | each ADR states decision, evidence, rejected options | done |
| 4 | T1 workspace and pins | `cargo metadata` resolves; pure crates test alone | done |
| 5 | T2 `safe_save` (worker) | its tests and clippy green; reviewed by the main session | done (fb9c1cc, cc06a39; merged 7fdb414) |
| 6 | T3 `pi_rpc` (worker) | its tests and clippy green; reviewed by the main session | done (84e6468, 097b00c) |
| 7 | T4 menu table generator | `--check` 0 clean, 1 after a hand edit | done (28b4811; re-checked 0 and 1) |
| 8 | T5 app crate | `cargo test -p tessera`; live acceptance in the spec | done (973a1b2; live R1–R7 on the debug build, pi from a bare `PATH`) |
| 8a | Zed's logs stay in Tessera's folder (found live: every launch truncated `~/Library/Logs/Zed/telemetry.log`) | `zed_logs_stay_in_tesseras_data_folder` fails without the vendored `paths` patch, passes with it | done (ba940d2) |
| 8b | The built `Tessera.app`, started by launchd, with a real pi answer | byte-exact save, quit prompt, pi found without `TESSERA_PI` | done (live at 95e66f8: CRLF save byte-exact, real pi answered, Zed's telemetry.log untouched) |
| 9 | T6 `init.sh`, `build.sh`, docs | `./init.sh` green | done (95e66f8; `./init.sh --app` all 8 checks pass) |
| 10 | Review: crossed review on Codex (see Recorded conflict), mneves-verify, code-review, improve | no open finding above low | done: verify 3 FAIL (Save All) fixed 1f6a6ca; verify 4 FAIL (folder refusal named the folder) fixed 33c3a1c; verify 5 (Fable, fresh, full, at 33c3a1c) PASS, all 8 criteria |
| 11 | Release 0.3.0: CHANGELOG, merge, tag v0.3.0, cleanup, `cargo clean` | tag on origin; `git status` clean | done: v0.3.0 at 031c829 on main (2026-11-16); feat/rust-zed deleted; evidence folders cleaned; `cargo clean` waits until no worker builds |

## Full coverage (owner goal, 2026-11-16)

"Implement all features, do not stop until all Notepad++ features are implemented and verified."
Measured by `docs/spec/command-coverage.md` (15-roadmap.md): every command of v8.9.9's main menu
performed, or disabled with a recorded reason. Each release ships a working app and passes
`./init.sh --app`, a crossed review and a fresh source-blind verification before its merge.

| # | Release | Scope | Acceptance | State |
|---|---|---|---|---|
| C1 | 0.4.0 command wave | every missing command a linked Zed action performs, and the small Tessera ones (map: scratchpad command-wave-map.md, to be checked in as docs/specs/command-wave/) | coverage rises by every ZED/SMALL row; one test per Tessera command; live spot checks | built: 191 of 480 performed; crossed reviews closed (last: 9bb18d8 PASS); next: gate, fresh verify, release |
| C2 | 0.5.0 M1 encodings | 05-encodings parity | 15-roadmap M1 exit checks | planned |
| C3 | 0.6.0 M2 session and lifecycle | 02-formats/session, 03-editing; carries Codex review 4 (P2, plausible): AppleScript `quit` replies before the question is answered (suspend the event, reply userCanceledErr on Cancel); the refused-save slot is process-global (scope it to the quit); the quit question names a launched file "untitled" | M2 exit checks | planned |
| C4 | 0.7.0 M3 search | 04-search, ADR 0013 | M3 exit checks | planned |
| C5 | 0.8.0 M4 languages and styles | langs, stylers, UDL | M4 exit checks | planned |
| C6 | 0.9.0 M5 macros, Run, shortcuts | 06, 09, shortcuts | M5 exit checks | planned |
| C7 | 0.10.0 M6 panels | 07-panels | M6 exit checks | planned |
| C8 | 0.11.0 M7 preferences, l10n | 08, config | M7 exit checks | planned |
| C9 | 0.12.0 M8 plugins | 10-plugins | M8 exit checks | planned |
| C10 | 1.0.0 M9 macOS integrations, coverage complete | 12-macos-integration | no "missing" row without a reason | planned |

## Full coverage, integration plan (2026-11-19)

The owner's goal is: "implement all requirements; verify all work as intended; no video proof". The owner delegated design calls ("decide what it is best; do not stop to ask me") and pre-authorized merging to `main` and tagging after verification. There is no deploy target, because Tessera is a local app: "deploy" means `./build.sh --install` and a smoke check of the installed app.

Integration branch: `feat/integration`. Milestone branches merge into it in order, and each merge is proved (workspace tests, clippy `-D warnings`, fmt) before the next one starts. Briefs, reviews and logs live in `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/notepad++_macos/briefs/`. Gaps live in `punchlist.md` there.

### Release-level acceptance

- Every command in v8.9.9's main menu is either performed or disabled with a recorded reason (docs/spec/command-coverage.md).
- Notepad++'s own oracles pass:
  - PowerEditor/Test/FunctionList expected results;
  - UrlDetection cases;
  - the xmlValidator schemas, checked against the files Tessera writes;
  - round trips of the shipped model files.
- `./init.sh --app` is green.
- A Codex review of the integrated save, door, plugin and CLI code runs, followed by fixes. Further P1s are recorded as ADR limits under the owner's rule.
- mneves-verify (fresh context, non-Opus) passes, including a hands-on check of the built app with no video.
- mneves-prune-tests, comment pruning and the RUST-GUIDELINES unsafe rule (`// SAFETY:` on every unsafe block, `clippy::undocumented_unsafe_blocks`) are applied.

### Tasks

| # | Task | Acceptance | State |
|---|---|---|---|
| I1 | Merge M1 + M2 (save designs) | M2 checkers + M1 door tests green | done 79041cd; my proof 407/0 |
| I2 | Merge M4 | settings checker green | done de75af6 |
| I3 | Codex review of merged save/door; fix all | review-int1 → fixes b1103b4..75d5330 | done; my proof 583/0 |
| I4 | Final Codex pass; further P1s → ADR 0018 limits 8–10 (owner rule) | a2d9075 | done |
| I5 | Merge M3, M5, command-wave, M7 | per-merge proof; FilesDoor adapts Replace in Files | done 51bbe6a; my proof 1040/0; 419/480 performed |
| I6 | M9: CLI + agent mode; adversarial review ×2; fixes | review-m9, review-m9b closed (98f5f5e); residual recorded in ADR 0021/0012 | done |
| I7 | Merge M9 + M6 | per-merge proof | done c74394b, b3baadb; 1132/0; 429/480 performed |
| I8 | M6 fixes round 2 (panel moves no file, Function List budget and stale rows, drag cache, multi-caret) | spec-m6-fix2 | done 2e1b79c |
| I9 | M8 plugin host fixes (consent, allowlist, code binding, sandbox, removal, deadlines, run identity) | spec-m8-fix1 + follow-ups | done 969469f |
| W-A | Wave A: Rename, sessions, New Instance, change history (done ac5c52e); restore + snapshots off by default, sync views, tail -f, session gaps (spec-wave-a2) | per-command red tests | done 5b8338d, afeae00 |
| W-B | Wave B: comments, binary paste, custom date, search engine, read-only bit, contextMenu.xml, all 95 languages, Path Completion prefix, Column Editor persistence, Print header and footer | per-item red tests | done 0d438c6 |
| W-C | Wave C: Shortcut Mapper, Save macro, Run macro multiple times, Run dialog, Validate shortcuts.xml, UDL dialog, Windows dialog, ANSI decision, Character Panel arrows, Finder folder drop, Spotlight preference | per-item red tests | done a3bfe56 (C1), 4c2ad48 (C2); waves D and E: ceece86, 3912fe4 |
| O | Notepad++ oracles (spec-oracles) | before/after counts; all pass | done 356200b |
| H | Hardening: SAFETY comments + lint, comment pruning, mneves-prune-tests | clippy with the lint; a pruning list applied | merged 20cfc21 |
| G | Final gate: merge everything; coverage; init.sh --app; Codex whole-tree review; improve + code-review; mneves-verify with a live app check | all green | running: see the 0.4.0 run below |
| R | Release: version bump, CHANGELOG, docs, merge to main, tag, build.sh --install smoke, cleanup, cargo clean | tag on origin | pending |

### Decisions recorded this run

- Second-window rule: Tessera's own write rebinds only the document that wrote; another window reloads first.
- Session snapshots and backup are implemented but off by default (CFG-DEV); session.xml file restore follows rememberLastSession.
- Plugins are untrusted. The host API is gated by per-path consent and a command allowlist, and runs a private hashed copy.
- The CLI's `run` is editor-only; agent mode uses `--no-extensions` and only the user's pi `auth.json`.
- Folder as Workspace moves no file and starts no git process (`GIT_NO_LAZY_FETCH=1`).
- Left with reasons (5 of 480): View in IE, the updater and its proxy (Windows only), and RTL/LTR (GPUI text layout). View in Firefox, Chrome and Edge are performed.

## 0.4.0 run: the integrated release (2026-11-17 to 2026-11-20)

Branch `feat/integration`, from v0.3.0 (031c829) to 587b93b. Milestones M1–M9 and waves A–E
merged first (tasks I1–H above). This run then closed the Preferences rows still without effect in
five feature tracks, and fixed what Codex's whole-tree reviews found. Briefs, reviews and logs are
in `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/notepad++_macos/briefs/`; the triage of the rows is
`triage-prefs.md` there.

Result at 587b93b: 475 of 480 commands performed (`docs/spec/command-coverage.md`); 309
`config.xml` fields, 229 applied, 38 none on macOS, 33 no effect yet, 9 kept for other reasons
(`docs/spec/02-formats/config.md`).

### Plan and acceptance

Each track's acceptance is the common rules' (`spec-track-common.md`): per row, Notepad++'s
behavior with its `path:line` in the owning chapter, a test that fails without the change, the
row's config.rs string saying "applied" with its test, config.md regenerated, and a reclassification
only with a reason a reviewer would accept. Each ends with workspace tests (with the oracle),
clippy `-D warnings`, fmt, the release build, `vendor_zed.py --check` and the generator checks.

| # | Scope | Merge | State |
|---|---|---|---|
| T1 | Highlighting and view (51 rows): brace, tag and smart highlighting, margins, edge, symbols, themes from DarkMode, the Style Configurator's override, selection settings, lineWrapMethod | ad958ed | done; virtualSpace reclassified none on macOS (168f60e) |
| T2 | Find, search and results (44 rows): FindHistory, Searching, FinderConfig, FindWindowPosition, muteSounds | 5662e41 | done |
| T3 | Tabs, menus and typing aids (51 rows): tabContextMenu.xml, auto-insert, auto-completion keys, Language menu, Save All question, backspaceUnindent, lineCopyCutWithoutSelection | 5a28d81 | done; npcNoInputC0 reclassified none on macOS (09451c2) |
| T3b | Rest of T3: TabBar through the vendored pane, the four large-file gates, File > Open's openSaveDir, docPeekOnTab, titleBar, the incremental bar, columnSel2MultiEdit, the tab menu's state, greyed Cut and Copy | c247a30 | done; TabBar vertical and multiLine kept with reasons (34a64bd) |
| T4 | Files, sessions, print and large files: VIEW-EXT-1, large-file mode, backup on save, DetectEncoding, new-document defaults, Document List columns, sortFunctionList, toolbarButtonsConf.xml docs | eda843a | done |
| T4b | Rest of T4, on the same branch (55f1b06..ea08545): print options, KeepSessionAbsentFileEntries, sessionExt and workspaceExt, addNewDocumentOnStartup and useContentAsTabName, openSaveDir for the panels, panel state under `-nosession` | eda843a | done; docPeekOnMap kept with its reason; isFawSymlinkAllowed went to T5. The flake rates it was asked to measure (`unfinished_watcher_reload_never_keeps_a_later_conversion`) are not recorded in the repository |
| T5 | Leftovers of T1, T2, T4: isFawSymlinkAllowed, openSaveDir on every panel, multiSelection off, the Style Configurator's greying, Find in Projects, CR LF labels | 9951c26 | done |
| E | Review 3: snapshot busy guard, publication retry, payload code page, retired payloads | 93c9387 | done |
| F | Review 3: plugin openFile records and voiding, pi's stdin and channel bounds, private staging folder; pi's O1 findings recorded in ADR 0012 | 3884550 | done |
| G | Move and Clone to the other view, Close All but Pinned in both views, Function List rules through the settings door, one case fold, lockfile builds, stale docs | 7827745 | done |
| H | Review 4: the corruption backup's drafts, an untitled clone restored as one | 5ae2c76 | done |
| I | Review 4: openFile matched to its own window, pi files through the private writer, pi stderr and answer caps | ded4ba7 | done; workspace 1447 passed, 0 failed, 6 ignored (punchlist) |
| J | Review 5: backup permissions, queued reloads decided in turn, a plugin's open of a session file, the 2 GB question and capped read for session files | c899b32 | done |
| K | Review 5: Yes on a read-only edit stops Close All, tag matching's cost and character boundary, the pin kept by Move and Clone | ffa7d99 | done |
| — | `init.sh` and `build.sh` compile with the pinned rustc (`tools/pinned_toolchain.zsh`) | 587b93b | done |

At ad958ed (T1–T4 merged) the full proof was fmt clean, clippy clean, 1605 passed, 0 failed, 6
ignored (punchlist). No later full count is recorded.

### Reviews (Codex, read-only, threat model of chapter 01)

| Review | At | Outcome | Answered by |
|---|---|---|---|
| 3 | a5e4444 | Hold. The six P1s closed in review 2 stayed closed; encoding, drafts, quit, plugins and privacy partial; new P1s: a stale backup path after a rename, a failed publication skipping retries, pi's settings.json through an ancestor link, `models.json` helpers | fixes E, F; the backup rename, ancestor link and `models.json` recorded as O1 |
| 4 | 7827745 | Hold. Review 3's items closed; two partial (untitled clone sharing a payload, pi's ACLs); new P1s: retirement deleting the corruption backup's draft, plugin ownership matched across windows; P2s: Close All but Pinned's Cancel, a queued Clone making a third pane, pi's answer size | fixes H, I; the two P2s by T3 (6ebe924) |
| 5 | ad958ed | Hold. Review 4's items closed; new P1s: Close All after Yes on a read-only edit, a queued reload over a fresh edit, backups readable by others, plugin approval spilling into a session's files, tag matching hanging on long tags; P2s: session files past the 2 GB question, the large-file gates, a UTF-8 boundary in tag matching, a lost pin | fixes J, K; the large-file gates by T3b |
| 6 | 587b93b | Running when this was written: `review-final6.result.md` is empty | — |

Reviews 1 (65fa332) and 2 (9a2309e) were answered by fixes A–D (b167f4e, 9a2309e, 5fb8eac,
6d47b9a). Every review held the release; review 6 decides whether this round clears it.

### Recorded conflicts and decisions

- AGENTS.md says merging to `main` is the owner's. The owner pre-authorized the merge and tag
  after verification (2026-11-19); the owner's explicit word wins for this run.
- The model that built a change never reviews it: Opus built the tracks and fixes, Codex reviews.
- The threat model (chapter 01, 2026-11-20) applies from review 3 on: findings that need a
  same-user process (O1), an administrator (O2) or the user's own act (O3) are recorded in the
  owning ADR, not fixed.
- Snapshots and periodic backup are off by default (CFG-DEV-6), so quit asks about unsaved work
  (ADR 0015). The rejected option is Notepad++'s default, which would change quit silently.
- Reclassified with reasons in config.rs: `virtualSpace` and `npcNoInputC0` (none on macOS);
  `TabBar vertical`, `multiLine` and `docPeekOnMap` kept with no effect yet; `lightTabUseTheme`
  and `HighLightNonHtmlZone` change nothing in Notepad++ either.
- `tessera_find` stays a literal search (ADR 0021, 2026-11-20): a model-written regex would need
  a step budget.
- Merge resolutions recorded in the merge bodies: `DetectEncoding` had two readers, now one
  function (eda843a); a stale "Searching" row shadowed the applied one and a test now refuses two
  rows for one key (ad958ed); FILE-DIR-1 keeps T3b's File > Open sentence and T5's panel list
  (9951c26).
- Every integration build of this round before 587b93b was compiled by Homebrew's rustc 1.100,
  not the pinned 1.98.1, because `rustup run` left `PATH` alone (587b93b's body). The proof
  counts above were taken with that compiler; the release proof must be rerun with the helper.
- Text in `.scratch/upstream/zed/CLAUDE.md` asked agents to prepend text to README.md. It is data
  and was ignored.
- The docPeekOnTab test calls the pane's hook, not a real hover, because the hover leaked state
  into later GPUI tests (05fb982); the real hover path has no test.

### Known flakes (rerun alone, never loosened)

- `pi_rpc` `shutdown_terminates_a_child_that_ignores_stdin_eof` failed once under four parallel
  builds and passed 5 of 5 alone.
- `unfinished_watcher_reload_never_keeps_a_later_conversion` failed once at c317ab8 and passed
  twice alone.
- A `safe_save` ACL test failed once under load in T3b's run, then passed.
- The interleave test hangs only under fseventsd load and passes alone in about 160 s.

### Not this run

- The release itself: review 6's verdict, `./init.sh --app` with the pinned compiler, a fresh
  non-Opus verification with a live check of the built app (Print, the hash dialogs, the Finder
  double-click in Find results, the 24 Preferences pages, the Column Editor), the version date,
  the merge to `main`, the tag, `./build.sh --install` and its smoke check.
- App Intents (MAC-INT-2) and Quick Look (MAC-QL-1), deferred in chapter 12.
- `tessera-cli` reading standard input, its install item and man page; a live run
  of `tessera-cli wait` and of the agent extension with a real pi.
- Text Direction RTL and LTR, View in IE, the updater's items; vertical and multi-line tabs; the
  DarkMode chrome colours; `docPeekOnMap`; `virtualSpace`.
- Cleanup: the run's worktrees and branches, the SSD `cargo-target-*` folders, `m9-buildroot`
  and `old-internal-cargo-target-20261117` (punchlist).

## 0.4.0 release verification (2026-11-21)

- [x] Reproduce and fix tab insertion, Document List keyboard focus, and false CLI success. The
  source-blind run on `65cee47` recorded 9 pass, 2 fail, and 2 blocked. The tab and focus
  regressions went red before the fixes and passed after them.
- [x] Independent code review of `7799451`. It confirmed two remaining concurrent-start cases.
- [x] Prove both concurrent-start fixes. The signed app handled two direct CLI launches with one
  process, opened both documents once, and left the losing launch's settings and data absent.
  The app-side test sends a file and stdin during startup and confirms both use the first window.
- [x] Remove raw plugin output from debug logs for stderr, malformed records and rejected
  shortcuts. The 28 plugin RPC tests and Clippy with warnings denied passed. Independent source
  review confirmed stderr still drains and protocol errors still reach the caller.
- [x] Record the green pruning baseline at `7799451`: 1,844 Rust tests passed, six ignored.
  The app and Swift archive also built during this run. Source edits started after the Rust
  test stage, so a fresh run must prove the exact release candidate.
- [x] Run `./init.sh --app --archive --advisories` at clean `7b91c65`. All 18 checks passed.
  The workspace recorded 1,845 passes, zero failures and six ignored. The app passed strict
  deep signature verification. See `tests.json` for the executable hashes.
- [x] Apply the seven test removals, one duplicate fixture removal and two redundant
  assertion removals listed below, with the owner's approval. The Quick Look and App Intents
  harness passed all eight remaining checks.
- [x] Rerun all retained tests on clean `e0d070b`. All 18 checks passed, with 1,840 Rust tests
  passed, zero failed and six ignored. The five fewer Rust passes account for the approved cuts.
- [x] Rerun the focused Save As checker after restoring its exact-once fixture-name guard.
  Both workspace runs passed the fixture guard. The largest checker completed all 1,009
  orderings, but exceeded its 90-second budget alongside other tests. It passed alone in
  35.8 seconds. `init.sh` now runs the three real-filesystem ordering checks serially before
  the remaining workspace tests, with the same assertions and time budget.
- [x] Run the full release proof at clean `8ec5cb2`. All 19 checks passed. Rust recorded 1,839
  passes and six ignored, including all three isolated ordering checks in 30.12 seconds. A
  discarded run used `/private/tmp`, which removed the parent symlink that one `safe_save`
  fixture expects. The full proof used `/tmp`.
- [x] Reproduce two panel keyboard defects on signed `3be3e17`. Function List's arrows left
  the selected row unchanged, and Folder as Workspace's Enter did not open a file or toggle a
  folder. Project Panel navigation worked through the same keyboard driver.
- [x] Build the panel corrections at `a5825bd` and run the full proof. All 19 checks passed,
  with 1,839 Rust passes and six ignored, plus 390 archived Swift tests. The independent build
  and suite build have identical Mach-O bytes before the signature. No repository tests were
  added for the panel correction (`cccc` measured cognitive complexity 3 and 2).
- [x] Independently exercise the panel corrections on the signed `a5825bd` bundle. Up and Down
  selected both Function List symbols with no caret move until Return. The search field kept its
  own keys. Folder as Workspace opened the selected file, expanded a selected directory, and
  confirmed the selected item when a context menu held focus.

The final verdicts and installation evidence live outside the tracked release tree. The security
decision at `.scratch/security-gate/<release-commit>/production.json` binds the audited tree
and names the owner-approved exceptions for this Mac-only release.

The owner approved the SEC-23 AI spend and rate cap waiver on 2026-11-21 for this release on
his Mac. Tessera uses the account and model provider configured in pi. The waiver expires
before distribution beyond his Mac or publication of the repository.

The fresh independent check of `e0d070b` passed editing, the CLI, no unrequested network,
and preservation of Zed state. The locked console left nine criteria blocked. Both packages
passed strict deep code signing and contained the same executable bytes before their signatures.
For the complete verdict and executable hashes, see `tests.json`.

The independent security preflight found two SEC-18 gaps. Plugin file grants had no historical
audit trail. Run commands copied program output into the default log. The Run change now keeps
stdout and stderr byte counts, exit status, and fixed-text failure diagnostics. The native
handoff type-checked and the isolated stream check logged only the counts and exit status.
An isolated check also confirmed the logger suppresses raw shell-capture warnings from Zed
while retaining unrelated logs. The plugin permission audit writes metadata to macOS unified
logging. It tracks actual buffer access and session approvals through grant and expiry, and
records saved enablement changes. SDK Clang compiled the shim, the Cargo build script produced
the archive, and pinned Rust linked it to the wrapper. Workspace Clippy caught one test fixture
still using the old save method signature. The fixture now passes a candidate record through the
same persistence method, and Clippy passed with warnings denied. The `3be3e17` 0.4.0 bundle
passed strict deep code-signature verification and `tools/check_bundle.py`. Its shell-capture
smoke verified that the synthetic shell ran and its stderr marker stayed out of Tessera's logs.
The independent native check on the same signed bundle observed Run's 29 stdout bytes, 36
stderr bytes and exit status 7. None of the fixture's three raw markers appeared in the logs.
The verifier retrieved 13 permission events for enablement, denial, session grants and
expiry, and disablement. No event contained raw paths or text.

The owner approved the revised data-at-rest disclosure for the Mac-only 0.4.0 release on
2026-11-21. This approval covers SHA-256
`9a90554e838612d90c49e46788c05dbe350af8ef7f9d4bb3e0dfdfcc1914fd9b`. The offline advisory
database matched RustSec's current commit at the preflight check.

### Test pruning candidates before edits

The read-only survey covered active first-party Rust, the script and Apple harnesses, and the
archived Swift tests. The Swift archive has its own maintenance scope. Proposed active cuts:

| Candidate | Retained proof and risk |
| --- | --- |
| `one_rule_checker.rs`: `save_as_replaces_only_what_the_panel_approved`, `chained_saves_stay_on_their_entry`, `save_as_never_rebinds_after_its_panel`, `eviction_never_binds_an_unread_replacement` | `every_ordering_after_the_panel_keeps_the_one_rule` executes the same seven scenarios using the same fixtures, interleavings, assertions and fresh filesystem. Preserve explicit fixture membership in that test and update ADR 0018. |
| `pi_rpc/tests/client.rs`: `client_is_send_and_sync` | `a_whole_document_prompt_returns_before_pi_reads_stdin` moves `Arc<Client>` to another thread, requiring the same `Send + Sync` bounds at compile time. |
| `apple/Tests/main.swift`: `a session reads its views, files and active marks` | The existing exact preview test reads the same bytes and checks the active view and file, file order, language, read-only flag and unsaved indicator. The parser refusal checks remain. |
| `tools/vendor_zed_test.py`: `test_the_vendored_tree_matches` | The dedicated `vendor-zed` check in `init.sh` verifies the same pinned revision, reconstructed crates and differences. The standalone Python test file retains the generator's individual behavior checks. |
| `commands/edit.rs`: repeated accented sort case in `LINE_CASES` | The first row runs the same command and asserts identical sorted output and byte-for-byte Undo against the same fixture. |
| `toolbar.rs`: `menu_item` lookup in `every_button_draws_something` | `the_toolbar_follows_config_xml` renders each button through the same lookup. Keep the icon-or-label assertion. |
| `plugins/tests.rs`: `commands::handles` assertion in `the_plugins_menu_without_plugins` | `coverage_doc_is_current` guards the command's exact coverage row. Keep the empty-menu order and presence checks. |

## Release 0.4.2 (2026-11-24)

- [x] Adapted `View › View Current File in › IE` (`IDM_VIEW_IN_IE`) as **Browser**, resolving the macOS default web browser through `NSWorkspace` and opening the saved file (`478 of 480` menu commands performed; 1 recordable command unperformed).
- [x] Created and wired the native macOS 26/27 Liquid Glass app icon (`apple/AppIcon.icon`, compiled via `actool` into `Assets.car` + `AppIcon.icns` fallback, verified by `tools/check_bundle.py`).
- [x] Cleared `SEC-11` non-`RENAME_SWAP` backup rollback preservation (`crates/safe_save/src/lib.rs`, `WriteWithBackupError::SaveWithKeptBackup`, `crates/tessera/src/fs.rs`).
- [x] Cleared Quick Look 64 MiB / 10,000-entry load verification: replaced buffered loading with single-threaded `O_NONBLOCK` + `fstat` + `libxml2` SAX2 push parsing (`maxBytes`, `maxFiles`, `maxDepth`, `maxElements`, `XML_PARSE_NONET`), dropping 64 MiB peak memory footprint from `141.5 MiB` / `5,736.5 ms` to `8.4 MiB` / `51.9 ms` (`14/14` Swift tests passing).
- [x] Cleared `gate:audit`: completed independent line-by-line review of `3f813c01..224f796f` (11 findings fixed) and independent review of the `0.4.2` delta (`e4204a84..8c44af37`, all findings fixed).
- [x] Full `./init.sh --app --advisories` passed `18/18` checks on `3c6d68f1` (`dirtyTree: false`), building and signing `Tessera.app` `0.4.2` (build `1452`), installed and verified at `~/Applications/Tessera.app`.
