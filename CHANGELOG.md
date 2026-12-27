# Changelog

Notable changes to Tessera and Agents Notes. Versions follow [Semantic Versioning](https://semver.org).

## 1.0.0-beta.13 — 2026-12-27

### Fixed

- **Validate shortcuts.xml** now says why when it cannot validate the file. If macOS refused access to
  the Keychain, it did nothing and only wrote to the log, and macros and Run commands stayed blocked.
  Saving a macro, a shortcut or a Run command reports it too, as does a `config.xml` that cannot be
  written, which could block them again at the next start.
- Signing `shortcuts.xml` no longer replaces a `config.xml` that Tessera could not read.

### Security

- **Agents Notes for Linux:** `zbus` moves to 6.9.0, which fixes RUSTSEC-2026-0724, a message that cuts a
  program off from D-Bus. GPUI also uses the 5.x series, which has no fix. There the worst case is a frame
  rate that ignores the power mode; no note is affected
  ([verdict](docs/security/dependency-advisories.md)).

### Development

- The menu sweep works with the current `cua-driver`, and no longer needs a Mac in English. It went
  through beta 12's 480 commands: 453 behaved as they should, 23 are left out on purpose, 4 show no
  result it can see and none failed ([results](docs/specs/perf-hillclimb/beta-12.md)). Typing and
  scrolling lag are measured there too.
- `./init.sh` ends when nobody reads its output any more, instead of hanging.
- A `fast-release` Cargo profile makes repeated local builds quicker. Releases do not use it.

## 1.0.0-beta.12 — 2026-12-22

### Fixed

- **AI panel:** Stop now ends the request you see. It could end an idle pi while an agent was
  starting, and it hid itself while the agent worked. A stopped agent also ends when it never
  answered.
- **Agents Notes:** text typed while a note moves to the Trash is kept.
- **iOS apps:** banners, search results, progress and counters no longer push the text or the list
  under your finger. Touch targets are at least 44 points, and the notes inspector shows its title
  and close button on iPhone. The Markdown preview keeps paragraphs, headings and lists apart.
- **Agents Notes for iOS:** saving keeps a byte order mark, and a new title that would break the
  links to a note is refused. A link in the Markdown preview opens only if it is a web address.
- A `TRASH` folder in any letter case is the Trash, not a folder of notes.
- A `]]` after many unclosed `[[` no longer makes a note slow to scan: 64 KiB took 288 ms and now takes
  0.27 ms.
- When npm fails while an agent installs, its error code is kept, so the fallback to an older
  version runs.
- Two shortcut files signed for the first time at once now share one signing key.

### Changed

- Zed moves to 1.33.0 and GPUI to the revision it names. Every other dependency is at the newest
  release that Zed's versions allow. 55 of the 57 accepted security advisories are resolved.
- Zed 1.33 may download Node by default. Both apps refuse that, and never run a Node they find.
- Matching a brace 1 MiB away is 12 times faster, and a tag 1.7 times
  ([measurements](docs/specs/perf-hillclimb/beta-12.md)).
- CI runs both apps' own tests, and every job has a time limit.

### Removed

- A file copy path, a second secret scanner and three test-only SHA-256 implementations that
  nothing else used.

## 1.0.0-beta.11 — 2026-12-16

- Add persistent conditional `ETag` / `If-None-Match` HTTP registry caching across
  `agent_panel` and `agentnotes` (`safe_save`), exclude `304 Not Modified` from
  `InstallWindow::send` redirect rejections, and verify with TLA+ (`docs/formal/registry-cache/`,
  3/3 EXPECT checks), cutting conditional fetches by 90.3% vs gzip (`13,219 B -> 1,280 B`)
  and 98.4% vs uncompressed (`79,476 B -> 1,280 B`).
- Accelerate hot Rust & iOS core paths (`docs/specs/perf-hillclimb/beta-11.md`):
  SIMD `memchr::memrchr`/`memrchr2` backward plain search in `npp_core` (`4.8×–144.2×` on
  9.12 MB), single-pass `notes_core::Index::build_with_extra` + $O(N)$ `extract_headings`
  cursor in `agentnotes_ios_core` (`4.39 ms` 200-note scan [6.69×], `0.12 ms` 1,000 headings
  [74.4×]) preserving all `beta.10` boundary hardening, `tessera::highlight::Lexed` lookup
  tables, and zero-alloc `agentnotes` HTML escaping (`2.15×`, `1.60×` with deduplicated
  heading `id`s).
- Harden web & mobile layout stability and iOS concurrency: modern zero-CLS CSS
  (`scrollbar-gutter: stable`, `scroll-margin-top`, tabular numbers, responsive math SVG) in
  `agentnotes` HTML export verified at `CLS = 0` in headless Chrome CDP across desktop and
  mobile viewports; constant-height `NoteEditorStatusBar`, TLA+ state machines
  (`agentnotes-ios-editor`, `agentnotes-ios-library`), and a `@MainActor` concurrent save/flush
  livelock fix in `AgentNotesIOS` (`NoteEditorModel` clears `inFlightSaveTask` inside the task
  `defer` and drains queued dirty/version requests sequentially; 18/18 `AgentNotesIOSTests`).
- Expand property suites (`agentnotes_ios_core` 4/4, `npp_core::bug_ledger_properties` 17/17,
  including leading-`/` validation in `validate_rel_folder`), refactor top production
  cognitive-complexity hotspots (`Find::run`, `links::mark`, `matched_tags_pos`,
  `html::render_event`, `integer_compare`), remove dead FFI helpers, apply empirically filtered
  `[profile.dev.package]` `opt-level = 3` (`run_workspace` proptests 3.29×–3.94× faster) + CI
  speedups, align `flate2 1.1.11` / `pulldown-cmark 0.13.6` / `roxmltree 0.21.3` and compatible
  lockfile crates (`indoc`, `inventory`, `jobserver`, `unindent`). Upstream Zed remains pinned
  at `v1.32.0` (`v1.33.0-pre` is prerelease); `@ui-sdk/*` is not applicable to these native
  Rust/GPUI and SwiftUI apps with script-free HTML export.

## 1.0.0-beta.10 — 2026-12-16

- Harden `agentnotes_ios_core` FFI and vault boundaries: check argument length limits
  against `isize::MAX`, validate root/relative paths and disallowed characters, cap
  note creation at 16 MiB, bind vault folders via `O_NOFOLLOW`, route atomic writes
  through `safe_save::Folder::write_checking_revision`, guard trash/rename moves
  with `VaultLock` and `0o700` staging, and skip duplicate-title wikilink rewrites.
- Fix `AgentNotesIOS` lifecycle, concurrency, and accessibility gaps: preserve prior
  file bindings on read failures, start security-scoped access before creating
  external bookmarks with stale bookmark refresh and `deinit` release, serialize
  async saves with `loadGeneration` and `lastVersionedText` tracking, abort note/vault
  switches when active flush fails, add IME `markedTextRange` and `backgroundTask`
  guards, surface exclusion errors, and adapt status/row layouts for Dynamic Type and
  differentiate-without-color.
- Fix `TesseraIOS` highlight geometry and state edge cases: bound `MatchHighlightOverlayView`
  to the viewport with binary-searched visible match painting, separate `isLossyLocked`
  from `.editingDisabled` read-only state in `DocumentInspectorView`, guard task
  cancellation tokens and closing-state shortcuts, ensure `DocumentBrowserView` waits on
  dismissing sheets and cleans up failed export presentations, and enlarge inline find
  and conversion banner controls to 44pt+ hit targets.
- Pre-validate staging/target directories and symlinks in `build.sh` and
  `crates/agentnotes/bundle.sh`, replace predictable `.$$` staging with `mktemp -d`,
  pass `SDK_STAT_CACHE_ENABLE=NO` in `ios/build_ios.sh`, and sync version/command counts
  across docs.

## 1.0.0-beta.9 — 2026-12-15

- Reuse the Swift object path when the fresh compile matches byte for byte.
  This lets Cargo skip relinking an unchanged Tessera bundle. Add a concurrent
  publication model and two negative controls.
- Restore Rust caches on every CI run and upload them only from main.
  Preserve the same four jobs and all test commands.
- Update 17 packages in the lockfile and move the workspace and function list
  readers to quick-xml 0.42. Retain rust-embed, rust-embed-impl and
  rust-embed-utils at 8.11.0. Version 8.14 generates a reference to
  EmbeddedCompressedFile missing from Zed v1.32.0’s util re-exports.
  Keep yawc at 0.4.3 because 0.4.4 gates the connector Zed uses behind a
  feature disabled by its manifest.

## 1.0.0-beta.8 — 2026-12-14

- Mark All and token styling merge two ordered sets of marks in one pass.
  On 20,000 matches, adding a second term fell from 1,067 ms to 0.39 ms.
  Repeating the same marks skips the merge and fell from 719 ms to 0.29 ms.
- Enable Boost’s cache lock before compiling its regex headers. Concurrent
  searches could corrupt the shared cache and abort the Linux test process.
- Find All formats each matching line once and reuses byte offsets for whole
  UTF-8 characters. Building the dense result list fell from 141 ms to 0.28 ms.
  See [the benchmark and limits](docs/specs/perf-hillclimb/beta-8.md).

## 1.0.0-beta.7 — 2026-12-14

Public beta release of **Tessera** (native macOS editor compatible with Notepad++ v8.9.9),
**Agents Notes** (macOS & Linux Markdown notes app), and **TesseraIOS** & **AgentNotesIOS**
(native iOS/iPadOS 26+ companions), built on **Zed v1.32.0** and **Rust 1.100.0**.

### Tessera (macOS)
- **Notepad++ `v8.9.9` / `v8.9.9.1` & Nextpad++ `v1.1.4` parity:** 478 of 480 main-menu commands
  implemented (`View › View Current File in › Browser` opens the saved file in macOS's default
  browser; the two Windows updater entries stay visible and disabled); full `config.xml` (309 fields),
  `langs.xml`, `stylers.xml` (with model-to-user `modelDate` merge and dated private backups),
  `shortcuts.xml`, `session.xml`, and UDL format round-trips; Search Results inline filter bar,
  Document List column toggles, 95 `nativeLang` localizations, 93 BCP-47 `.lproj` bundle stubs,
  and Finder/Dock folder drops.
- **Encodings, line endings & safe saves:** all 46 Notepad++ code pages, `uchardet` encoding
  detection, CR-only and mixed EOL preservation with single-pass ordered exception updates,
  NUL-bearing text handling, atomic `safe_save` writes bound to the loaded file identity with
  durable folder fsyncs, unsaved-work close/quit guards, session snapshots, backups, and
  discarded untitled rescue (`File › Rescued Documents`).
- **Editing, search & highlighting:** Boost regex search (Find, Replace, Find in Files/Projects,
  Count, Mark, Incremental bar), Unicode-safe Lexilla 5.5.5 syntax highlighting (81 lexers) with
  per-style font metrics, brace/tag/smart highlighting, auto-completion, macros, and Shortcut
  Mapper.
- **Panels & macOS integrations:** Function List, Document Map, Document List, Folder as Workspace,
  Project Panels, Clipboard History, Character Panel, Style Configurator, Preferences (24 pages),
  out-of-process sandboxed JSON-RPC plugins, `tessera-cli`, Quick Look session previews, macOS
  Services, Shortcuts App Intents, Liquid Glass app icon, and `Tools › Tessera` power tools
  (Pattern Playground, Extract Matches, Process Lines Containing, Highlight Patterns, Diff/Compare,
  Text Filters, Hex Dump, `.gz`/`.bz2` read-only viewing, `.editorconfig` indent support).
- **Performance & local-by-default AI:** large-file LF buffer reuse and direct rope selection
  reading, linear multi-line indent/dedent, fast ANSI loss checks and `memchr`-accelerated
  URL/XML/plain scans, idle I/O worker retirement, opt-in `pi` over RPC (`pi_rpc`), and sandboxed
  ACP agents (`codex`, `gemini`) with bounded gzip catalog transfer.

### Agents Notes (macOS & Linux)
- **MiaoYan `V4.12.0` parity:** vault and library management, 8 single-undo UTF-8-safe Markdown
  formatting toggles (`Bold`, `Italic`, `Strikethrough`, `Inline Code`, `Fenced Code Block`,
  `Link`, `Blockquote`, `Task Toggle`), descriptor-bound note duplication with exclusion carry-over,
  `agentnotes://` deep links, search and agent shortcuts, and native pt-BR application menu bar.
- **Live preview & exports:** GFM, tables, task lists, footnotes, callouts, wikilinks, vendored
  MathJax 4.1.3 in a bounded QuickJS sandbox with LRU SVG caching and zoom invalidation, live
  preview asset reuse across repaints, zero-network HTML export with strict CSP and reserved image
  bounds, cached-font PNG export, zero-copy ASCII PDF export, and slide presentation mode.
- **Imports & sandboxed ACP agents:** Apple Notes and HTML import with automatic secret scanning
  into exclusions, exact 16 MiB image limits and URI/path hardening, durable Trash/undo state
  machine, and OS-enforced sandboxing (`sandbox-exec` on macOS, `bubblewrap` on Linux) over
  descriptor-bound vault snapshots with exclusion enforcement and reviewable `Aplicar`/`Desfazer`
  changesets.

### iOS & iPadOS Companions (TesseraIOS & AgentNotesIOS)
- **`TesseraIOS` (`crates/tessera_ios_core`):** native Swift 6 SwiftUI companion for iOS/iPadOS 26+
  with Liquid Glass controls, modular browser, editor, inline Boost regex Find & Replace, Document
  Inspector, stable-width telemetry bar, snapshot-bound lossy-save approval, safe close
  preservation of unsaved edits, and `safe_save` atomic writes.
- **`AgentNotesIOS` (`crates/agentnotes_ios_core`):** native pt-BR Markdown vault companion built on
  `notes_core` and `safe_save`, featuring diacritic-insensitive search, `[[wikilinks]]`, local
  version history, pins, agent exclusions, and secret detection.

### Verification & Hardening
- Built on pinned **Zed `v1.32.0`** (`10` audited vendored patches tracked in
  [docs/spec/portability-ledger.csv](docs/spec/portability-ledger.csv)) and **Rust `1.100.0`**
  with locked dependency pins ([docs/spec/16-upstream-tracking.md](docs/spec/16-upstream-tracking.md)).
- **146 formal model and trace expectations** across **24 TLA+ workflows** (`docs/formal/check.sh`,
  Everystate `0.4.12`) covering `safe-save`, `reload`, `vault-duplicate`, `vault-move`,
  `library-undo`, `run-apply`, `agent-permission`, `snapshot-payload`, `close-rescue`,
  `external-monitor`, `macro-playback`, `find-session`, `app-position`, `pi-rpc`, `plugin-rpc`,
  `install-proxy`, `preview-sync`, `preview-assets`, `text-filter`, `ios-edit`, `ios-find`,
  `ios-open-queue`, `ios-save-recovery`, and `ios-save-approval`.
- **Security & test suites:** scoped macOS Seatbelt network rules, global-IP SSRF egress checks in
  the ACP install proxy, restricted MathJax/SVG rasterization, ASan/UBSan C/C++ sanitizer lanes
  (Lexilla, Boost regex, uchardet), historical bug-ledger property tests, and macOS/Linux/iOS
  verification (see [docs/specs/perf-hillclimb/beta-6.md](docs/specs/perf-hillclimb/beta-6.md)
  and [docs/specs/perf-hillclimb/beta-7.md](docs/specs/perf-hillclimb/beta-7.md)).
