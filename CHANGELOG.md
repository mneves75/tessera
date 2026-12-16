# Changelog

Notable changes to Tessera and Agents Notes. Versions follow [Semantic Versioning](https://semver.org).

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
