# Changelog

Notable changes to Tessera and Agents Notes. Versions follow [Semantic Versioning](https://semver.org).

## 1.0.0-beta.8 — 2026-12-14

- Mark All and token styling merge two ordered sets of marks in one pass.
  On 20,000 matches, adding a second term fell from 905 ms to 0.35 ms.
  Repeating the same marks skips the merge and fell from 633 ms to 0.22 ms.
- Enable Boost’s cache lock before compiling its regex headers. Concurrent
  searches could corrupt the shared cache and abort the Linux test process.
- Find All formats each matching line once and reuses byte offsets for whole
  UTF-8 characters. Building the dense result list fell from 110 ms to 0.23 ms.
  See [the benchmark and limits](docs/specs/perf-hillclimb/beta-8.md).

## 1.0.0-beta.7 — 2026-12-14

- Idle I/O workers retire again after a burst of work. CI checks worker
  shutdown. The launch probe reports interrupt and package wakeups separately.
- Agents Notes checks import path reuse, link entities, formatting shortcuts,
  duplicate permissions and lock ordering. A new model reproduces the race
  that reading before locking would permit.

## 1.0.0-beta.6 — 2026-12-14

- **Tessera** opens large LF documents with fewer copies, reads selections
  directly from Zed's rope and updates mixed endings in a single ordered pass.
  A 50 MiB C file reached idle 25% sooner in the paired launch test.
- **Agents Notes** reuses live preview assets across repaints, replaces stale
  math rasters after zoom and reserves space for images in exported HTML.
- **TesseraIOS** keeps status controls stable as counts change, reduces encoding
  work and binds lossy-save approval to a single snapshot. Stale dialogs cannot
  discard later edits. Failed closes preserve unsaved changes.
- **Networking** uses bounded gzip for the user-requested ACP catalog. The
  measured HTTP transfer fell 83%. Local editing still makes no request.
- **Portability and checks** use Unicode-safe Lexilla classification, keep the
  full Linux suite, group the same 40 save interleavings and verify 144 model
  and trace expectations across 23 workflows with Everystate 0.4.12.
- Refreshed locked dependencies while retaining the [Zed-compatible pins](docs/spec/16-upstream-tracking.md).
  See the [measurement report](docs/specs/perf-hillclimb/beta-6.md) for
  workload definitions, limits and the unresolved idle wakeup regression.

## 1.0.0-beta.5 — 2026-12-10

Native **iOS/iPadOS companion (`TesseraIOS`)**, **Zed `v1.32.0` upgrade**, empirical **Hillclimb**
hot-path optimizations, expanded **TLA+ formal verification (106 checks)**, **SSRF/archive
security hardening**, and **cognitive complexity (`cccc`) refactoring** on **Rust 1.100.0**.

### Upstream Upgrades & Parity
- **Zed `v1.32.0` & GPUI `gpui#291` backport:** Rebased all 10 `vendor/zed/*.patch` files onto
  Zed `v1.32.0`, updated yanked crates (`async-tar 0.7`, `resvg 0.49`), added `Fs::is_symlink`,
  and enforced image decode dimension limits in GPUI (`docs/spec/16-upstream-tracking.md`).
- **Notepad++ `v8.9.9.1` & Nextpad++ `v1.1.4` parity:** Preserved manual `Capability::Read`
  across external file reloads (`documents/external_change.rs`) and kept active tab focus when
  closing background clean tabs (`commands/close.rs`).

### Performance (Empirical Hillclimb)
- **`npp_core::url::find`:** `memchr(b':')` early-exit and `OnceLock` default scheme caching
  reduced scan cost from `4964.12 us` to `27.92 us` (`177x` on microbenchmark).
- **`npp_core::xml_tags` & `inspect`:** `find_byte` / angle-bracket guard reduced XML tag matching
  from `13803.54 us` to `4970.25 us` (`-64.0%`), and zero-alloc `classify_kind` reduced
  diagnostic parsing from `229.79 us` to `175.04 us` (`-23.8%`).
- **`bench.py` workspace comparison:** `idle_instructions_m_per_s` improved `-10.1%` to `-13.0%`
  and `log idle_cpu_ms_per_s` improved `-15.1%` (`inet_sockets = 0`).

### Formal Verification, Security & Complexity
- **Formal state machines (`docs/formal/FINDINGS-v12.md`):** Formalized `install-proxy`,
  `find-session`, and `preview-sync` (`everystate 0.4.1`, **106/106** checks); fixed a 1-time
  teardown race in `EgressProxy::drop` (`install.rs`).
- **Security hardening (`docs/security/audit-28-checklist.md`):** Enforced global-IP routing
  (`is_global_ip`, blocking loopback, RFC 1918, CGNAT, RFC 1122 `0.0.0.0/8`, link-local, ULA, and
  IPv4-mapped IPv6 bypasses), HTTPS port `443`, and zero-userinfo URLs in the ACP install proxy;
  added traversal/protocol link tests and image magic-byte mismatch rejection tests.
- **Complexity & `proptest` coverage:** Split top `cccc` cognitive-complexity functions
  (`parse_slide_chunk`, `import_notes`, `render_svg`, `indent_each`, `tokenize_counting`,
  `render_markdown_to_pages`), lowering non-upstream cognitive sum from `21,045` to `20,837`,
  and added `proptest!` suites for `is_global_ip` and `url::find`.

### CI & iOS Companion
- **CI & `init.sh --app`:** Eliminated duplicate thin-LTO compilation of `tessera` under
  `./init.sh --app` and split non-Cargo macOS checks in `.github/workflows/ci.yml`.
- **TesseraIOS (`crates/tessera_ios_core`, `ios/TesseraIOS`):** Added a panic-safe C ABI core
  for `npp_core` encodings/EOLs, `npp_regex` Boost regex search/replace, and line tools, paired
  with a native Swift 6 SwiftUI `DocumentGroup` app with iOS 26+ Liquid Glass controls.

## 1.0.0-beta.4 — 2026-12-07

Comprehensive **Agents Notes** runtime stability, macOS integration, and live preview rendering
fix release built on **Zed v1.31.0** and **Rust 1.100.0**.

### Agents Notes — Stability, Menus & Preview Fixes (`crates/agentnotes`)
- **Fixed `SIGABRT` crash on `⌘N` / `Ctrl+N` (`NovaNota`) (`src/app.rs`):** Deferred
  `Library::create_note` at the window/app level (`window.defer`) outside `Workspace::update` so
  creating a note never re-enters `Workspace`'s active mutable borrow, and added a pt-BR notice
  when invoked without an open vault.
- **Eliminated `AgentDock` observer re-entrancy (`src/agent/mod.rs`):** Stored a direct
  `WeakEntity<Library>` handle on `AgentDock` so `recount` reads the library without calling
  `workspace.read(cx)` during `Workspace::update` (e.g., on `agentnotes://buscar` routes).
- **Added native pt-BR application menu bar (`src/menus.rs`, `src/app.rs`):** Wired `cx.set_menus`
  with complete `Agents Notes`, `Arquivo` (including `Exportar › HTML / PDF / PNG`), `Editar`,
  `Formatar`, `Ferramentas` (all 5 text transforms), `Ver`, and `Janela` menus, plus macOS window
  hide/minimize/zoom actions and a `+` ("Nova nota") quick button in the Library header
  (`src/library.rs`).
- **Fixed inline math truncation in live preview and HTML/PNG exports (`src/preview/math.rs`):**
  Disabled MathJax 4.1.3 default inline linebreaking (`output.linebreaks.inline = false`) so
  inline equations with operators (`$E = mc^2$`, `$a^2 + b^2 = c^2$`) emit one complete `<svg>`
  instead of breaking after the first token.
- **Fixed macOS LaunchServices `-psn_*` and top-level `--vault` launch args (`src/cli.rs`):**
  Filtered `-psn_*` arguments injected by macOS LaunchServices and accepted `--vault <DIR>` in
  top-level GUI launches.
- **Fixed preview toggle & window activation (`src/app.rs`, `src/preview/view.rs`, `src/main.rs`):**
  Made `⌘⇧V` (`AbrirPreVisualizacao`) toggle/close an existing preview for the active editor
  instead of stacking duplicate split panes or showing a false missing-note notice; switched
  formatting focus guard to `contains_focused`; activated the app after async window creation;
  and surfaced vault-picker errors as pt-BR notices.
- **Fixed installed `.app` bundle directory permissions (`crates/agentnotes/bundle.sh`):** Added
  `chmod 755 "$incoming"` before moving the staged bundle into `~/Applications/Agents Notes.app`
  so it installs as `0755` instead of `mktemp -d`'s `0700`.

## 1.0.0-beta.3 — 2026-12-07

Dedicated **Agents Notes** parity, performance, security, and real Linux verification release built
on **Zed v1.31.0** and **Rust 1.100.0**.

### Agents Notes — MiaoYan `V4.12.0` Parity (`crates/agentnotes`)
- **Markdown formatting actions (`src/format.rs`, `src/app.rs`):** Added 8 single-undo,
  UTF-8-boundary-safe formatting toggles matching `tw93/MiaoYan` `V4.12.0`
  (`Helpers/TextFormatter.swift:49-380`, `Views/EditTextView.swift:384-415`): Bold (`⌘B`/`Ctrl+B`),
  Italic (`⌘I`/`Ctrl+I`), Strikethrough (`⌘⇧X`/`Ctrl+Shift+X`), Inline Code (`⌘E`/`Ctrl+E`),
  Fenced Code Block (`⌥⌘C`/`Alt+Ctrl+C`), Link (`⌘K`/`Ctrl+K`), Blockquote (`⌘⇧9`/`Ctrl+Shift+9`),
  and Task Toggle (`⌘⇧T`/`Ctrl+Shift+T`).
- **Library & shortcut parity (`src/library.rs`, `src/ops.rs`, `src/routes.rs`, `src/app.rs`):**
  Added `DuplicarNota` (`⌘D`/`Ctrl+D`, descriptor-bound `Folder::read_at_most`/`Folder::create_like`
  numbered `<stem> (cópia).<ext>` preserving the source extension, with symlink/size refusal,
  `0600` permission preservation, and pre-creation `NoteMove` agent exclusion carry-over),
  `CopiarLinkNota` (`agentnotes://abrir?nota=...` round-trip verified), `CopiarCaminhoNota`,
  `FocarBuscaBiblioteca` (`⌘F`/`Ctrl+F`), and `AlternarAgente` (`⌘L`/`Ctrl+L`).

### Agents Notes — Performance (Empirical Hillclimb, `--release` median of 7 runs)
- **Keystroke vault-index storm eliminated (`crates/agentnotes/src/preview/view.rs`):** Stopped
  spawning uncancellable full-vault `Index::build(&vault)` disk walks on every
  `EditorEvent::BufferEdited`; moved refreshes to `EditorEvent::Saved`, focus, and note open with
  a single-writer cancellable `index_task`, isolated async link navigation (`nav_task`), and
  stale-entry pruning on `math_cache`.
- **MathJax renderer LRU cache (`crates/agentnotes/src/preview/math.rs`):** Added bounded
  `256`-entry LRU SVG cache on `MathRenderer` (never caches errors; clears on engine limit/restart)
  — `90.761 ms` -> `0.011 ms` (**8,251× faster** on repeated formulas).
- **PNG export system font database cache (`crates/agentnotes/src/export/png.rs`):** Cached
  `resvg::usvg::fontdb::Database` in `OnceLock` instead of reloading system fonts per export —
  `133.797 ms` -> `67.233 ms` (**1.99× faster**, `-49.75%`).
- **PDF export zero-copy ASCII & direct byte emission (`crates/agentnotes/src/export/pdf.rs`):**
  Added `nfc_cow` ASCII fast path and direct `Vec<u8>` command writer — `5.959 ms` -> `5.158 ms`
  (**1.16× faster**, `-13.4%` on 400-section ASCII export).

### Security & Linux Portability Fixes
- **HTML / Apple Notes importer & HTML export (`crates/notes_core/src/import/{html,mod}.rs`,
  `crates/agentnotes/src/export/html.rs`):** Enforced exact `MAX_EXTRACTED_IMAGE_BYTES = 16 MiB`
  decoded cap and strict padding checks on base64 image extraction; hardened `is_unsafe_uri` to
  strip ASCII control characters, leading `<`, and backslash escapes, block entity-obfuscated
  schemes (`&#`, `&colon;`), and reject `file:` and `data:` links (and blocked `file:` in HTML
  export's `is_dangerous_url`); fixed re-import idempotency for case-variant folder names on
  case-insensitive volumes (`disk_spelling` check in `import_notes`).
- **Dependency security update (`Cargo.lock`):** Upgraded `serde_json` `1.0.154 -> 1.0.157`,
  remediating `RUSTSEC-2026-0649` and `RUSTSEC-2026-0650` (`cargo audit` 0 vulnerabilities).
- **CLI hardening (`crates/agentnotes/src/cli.rs`):** Enforced `MAX_NOTE_BYTES` cap on
  `agentnotes new --text` and created `import-apple-notes --dry-run` probe directories with
  `run_workspace::create_private_dir` (`0700`).
- **Linux `-D warnings` fix (`crates/run_workspace/src/dir.rs`):** Removed duplicate
  `libc::ENOTSUP` arm in `#[cfg(target_os = "linux")]` `has_allow_acl_fd` (`ENOTSUP == EOPNOTSUPP`
  on Linux); verified all 8 Linux workspace crates (`clippy --all-targets -- -D warnings` + full
  `cargo test`, including `bwrap` sandbox tests) on real Arch/Omarchy Linux `x86_64`.

## 1.0.0-beta.2 — 2026-12-07

Performance, formal verification, Nextpad++ macOS parity, property testing, CI acceleration, and
security remediation release built on **Zed v1.31.0** and **Rust 1.100.0**.

### Security Fixes & Hardening (6-Phase Security Audit)
- **macOS ACP Seatbelt sandbox (`crates/agent_panel/src/sandbox.rs`):** Replaced unconditional
  `(allow network*)` in `MAC_TAIL` with scoped IP rules (`(allow network-outbound (remote ip)
  (literal "/private/var/run/mDNSResponder"))`, loopback IP bind/inbound), blocking sandboxed ACP
  agents from connecting to arbitrary host `AF_UNIX` domain sockets (`EPERM` regression test in
  `enforced_macos.rs`).
- **Agents Notes MathJax SVG rasterization (`crates/agentnotes`):** Disabled `usvg`
  `ImageHrefResolver` (`resolve_data`/`resolve_string` -> `None`, `resources_dir: None`) in both
  `export_png` and `rasterize_math_png`, preventing arbitrary local file reads and unbounded SVGZ
  decompression via `\mmlToken{mglyph}[src=...]`.
- **Agents Notes MathJax HTML export (`crates/agentnotes/src/preview/math.rs`):** Disabled
  `autoload`, `require`, `html`, and `action` TeX packages (explicitly retaining `[tex]/color`),
  blocked unsafe extension loads in `__mjload`, and rejected `<image>`, `<a>`, `<foreignObject>`,
  `<script>`, `href=`, and `xlink:href` in MathJax SVG output.
- **Stylers XML merge OOM & linear assembly (`crates/npp_core/src/formats/stylers.rs`,
  `crates/tessera/src/themes.rs`):** Capped extracted indentation slices (`MAX_INDENT_BYTES = 64`),
  enforced `MAX_FILE_BYTES` incrementally during merge, replaced quadratic `replace_range` edits
  with single-pass assembly, and seeded `stylers.xml.bak-<YYYYMMDD>` via `root.seed_private` with
  revision-bound `root.write_observed`.
- **Additional hardening:** Added `--ignore-scripts` to CI `everystate` install, wrapped
  `tessera_submit_front_document_intent` FFI entrypoint in `catch_unwind`, enforced `svg.at_limit()`
  inside `draw_code_box`, and guarded `npp_core::sort::sort_key` against `Columns.from > Columns.to`
  slice panics.

### Performance (Empirical Hillclimb, `--release` median of 7 runs)
- **Linear multi-line indent/dedent (`crates/tessera/src/commands/edit.rs`):** Eliminated $O(N \cdot L)$
  per-line `Doc::reline()` rescans — `32,941 ms` -> `8.22 ms` (**4,007× faster** on 50k lines;
  indent `12,211×`, dedent `19,127×`).
- **ANSI loss check & chunked EOL/marker scans (`crates/tessera/src/documents.rs`):** Precomputed
  `u128` ASCII round-trip mask, 1024-slot char cache, and rope chunk iteration — `3,945 ms` ->
  `11.83 ms` (**333.4× faster**; ASCII fast path `10,053×`).
- **Function List caret navigation (`crates/tessera/src/panels/function_list.rs`):** Shared parsed
  tree via `Arc<Vec<Item>>` with `ShownCache` — `103.8 ms` -> `22.78 ms` (**4.56× faster**;
  filtered `11.88×`).
- **Plain text gapped search (`crates/npp_core/src/search/plain.rs`):** Slice-based `memchr`/`memchr2`
  scanning and stack `[u8; 4]` buffers — `343.3 ms` -> `85.29 ms` (**4.02× faster**).
- **Agents Notes incremental index (`crates/notes_core/src/index.rs`):** `binary_search_by` +
  `copy_within` and disjoint field borrows — `55.51 ms` -> `35.34 ms` (**1.57× faster**).

### Nextpad++ macOS Parity & UX
- **Model-to-User `stylers.xml` upgrade merge (`modelDate`):** Preserves user customizations,
  comments, EOLs, and BOM while merging newly shipped styles/lexers with dated private backups.
- **Search Results Panel:** Added inline filter bar (`Match Case`, `Whole Word`, live hit count,
  `Clear`/`Escape`), visibility-aware `Copy`, `Copy Lines`, `Copy Pathnames`, `Fold all` /
  `Unfold all`, `Select all`, and `Clear all`.
- **macOS bundle & a11y polish (`Info.plist.in`, `build.sh`, `tools/check_bundle.py`):** Added TCC
  folder usage descriptions, `public.folder` (`Alternate`) document type for Finder/Dock folder
  drops, and 93 BCP-47 `.lproj/InfoPlist.strings` bundle stubs for VoiceOver and AppKit menus.
- **Document List:** Added right-click empty-area/header menu to toggle `Ext.` and `Path` columns.

### Formal Verification, Refactoring, Testing & CI
- **TLA+ suite expanded 80 -> 97 checks (`docs/formal/check.sh`, `everystate 0.4.1`):** Formally
  closed `V9-1..V9-3` in `VaultMove.tla` and added 3 new explicit state machines (`close-rescue`,
  `external-monitor`, `macro-playback`) with Rust enums and RAII Drop guards (`ClosingGuard`,
  `BatchPhase`, `MonitorGuard`, `QueueGuard`, `RecorderPhase`/`PlaybackGuard`, `HandingOnGuard`,
  `ReentrantCopyGuard`) plus `docs/formal/FINDINGS-v11.md`.
- **Deduplication & complexity reduction:** Removed dead `MacroRecorder`/`column_insert_*` and
  delegated duplicate transforms in `tessera_features` to `npp_core::text_tools` (`-180` net LOC);
  decomposed `parse_markdown` (`cccc` cog `225 -> 1`, max helper `14`) and `block_comment`
  (`cog 148 -> 19`).
- **Property tests & test pruning:** Added 23 bug-ledger property tests across `npp_core`,
  `plugin_rpc`, and `agentnotes::export` (strictly targeting `cccc > 5` functions), and pruned 2
  non-behavioral/duplicate tests via `mneves-prune-tests`.
- **Faster CI & `init.sh`:** Split fast-fail `fmt` job, cached `everystate@0.4.1`, overlapped
  `release-build` with `test` after serial `save-orderings` in `init.sh`, and parallelized
  `lane_other` with `GIT_OPTIONAL_LOCKS=0`.

## 1.0.0-beta — 2026-12-02

Initial public beta release of **Tessera** (native macOS editor compatible with Notepad++ v8.9.9)
and **Agents Notes** (macOS & Linux Markdown notes app on the same engine), built on **Zed v1.31.0**
and **Rust 1.100.0**.

### Tessera (macOS)
- **Notepad++ v8.9.9 parity:** 478 of 480 main-menu commands implemented (`View › View Current File
  in › Browser` opens the saved file in macOS's default browser; the two Windows updater entries
  stay visible and disabled); full `config.xml` (309 fields), `langs.xml`, `stylers.xml`,
  `shortcuts.xml`, `session.xml`, and UDL format round-trips; 95 `nativeLang` localizations.
- **Encodings, line endings & safe saves:** all 46 Notepad++ code pages, uchardet encoding
  detection, CR-only and mixed EOL preservation, NUL-bearing text handling, atomic `safe_save`
  writes bound to the loaded file identity with durable folder fsyncs, unsaved-work close/quit
  guards, session snapshots, backups, and discarded untitled rescue (`File › Rescued Documents`).
- **Editing, search & highlighting:** Boost regex search (Find, Replace, Find in Files/Projects,
  Count, Mark, Incremental bar), Lexilla 5.5.5 syntax highlighting (81 lexers) with per-style font
  metrics, brace/tag/smart highlighting, auto-completion, macros, and Shortcut Mapper.
- **Panels & macOS integrations:** Function List, Document Map, Document List, Folder as Workspace,
  Project Panels, Clipboard History, Character Panel, Style Configurator, Preferences (24 pages),
  out-of-process sandboxed JSON-RPC plugins, `tessera-cli`, Quick Look session previews, macOS
  Services, Shortcuts App Intents, Liquid Glass app icon, and `Tools › Tessera` power tools
  (Pattern Playground, Extract Matches, Process Lines Containing, Highlight Patterns, Diff/Compare,
  Text Filters, Hex Dump, `.gz`/`.bz2` read-only viewing, `.editorconfig` indent support).
- **AI & ACP agents:** opt-in AI panel with `pi` over RPC (`pi_rpc`) and sandboxed ACP agents
  (Codex, Gemini) producing reviewable edit proposals.

### Agents Notes (macOS & Linux)
- **Vault, library & preview:** MiaoYan-inspired Markdown library, editor, live preview (GFM,
  tables, task lists, footnotes, callouts, wikilinks, vendored MathJax 4.1.3 in a bounded QuickJS
  sandbox), zero-network HTML export with strict CSP, slide presentation mode, Apple Notes import
  with automatic secret scanning into exclusions, and durable Trash/undo state machine.
- **Sandboxed ACP agents:** OS-enforced sandboxing (`sandbox-exec` on macOS, `bubblewrap` on Linux)
  over descriptor-bound vault snapshots with exclusion enforcement, unified preview/snapshot link
  resolution, header-bounded raster image decoding (128 MiB budget), strict permission-option
  validation, verified npm package grants, and reviewable Aplicar/Desfazer changesets.

### Verification & Hardening
- Built on pinned **Zed v1.31.0** (`10` audited vendored patches tracked in
  [docs/spec/portability-ledger.csv](docs/spec/portability-ledger.csv)).
- **80 formal model checks** (TLA+ via `docs/formal/check.sh`) covering `safe_save`, `reload`,
  `vault-move`, `library-undo`, `run-apply`, `agent-permission`, `snapshot-payload`, `app-position`,
  `pi-rpc`, `plugin-rpc`, and `text-filter`, plus ASan/UBSan sanitizer lanes on vendored C/C++
  (Lexilla, Boost regex, uchardet) and historical-bug property test suites.
