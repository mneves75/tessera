# Changelog

Notable changes to Tessera and Agents Notes. Versions follow [Semantic Versioning](https://semver.org).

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
