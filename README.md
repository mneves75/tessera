# Tessera (`1.0.0-beta.11`)

A native macOS text editor compatible with Notepad++ v8.9.9 (working name; GPL-3.0-or-later),
together with **Agents Notes**, a cross-platform (macOS & Linux) Markdown notes app built on the
same engine, and **TesseraIOS** & **AgentNotesIOS**, native SwiftUI companions for iOS/iPadOS.

Tessera is a Rust app built on [Zed](https://github.com/zed-industries/zed)'s editor and workspace
crates (**v1.33.0**), with Notepad++'s menu bar and behavior on top, and opt-in AI requests through
[pi](https://pi.dev) or sandboxed ACP agents. It reads and writes Notepad++'s settings, themes,
user-defined languages, shortcuts, macros and sessions, and edits, searches and converts encodings
as Notepad++ does.

> **Status:** `1.0.0-beta.11` — feature-complete public beta. See [CHANGELOG.md](CHANGELOG.md) and
> [docs/SECURITY.md](docs/SECURITY.md) for verified boundaries and known residuals.

Beta 11 ships [empirical speed, wire-bytes, and layout-stability improvements](docs/specs/perf-hillclimb/beta-11.md) (conditional `ETag` registry caching, backward SIMD plain search, single-pass iOS vault scan, zero-CLS HTML export, `AgentNotesIOS` TLA+ state machines + concurrent save livelock fix, expanded property suites, and faster dev tests/CI) on top of Beta 10's security hardening.
Beta 10 hardens `agentnotes_ios_core` FFI/vault boundaries with `safe_save` revision checks, fixes async state races and accessibility/highlight issues across `AgentNotesIOS` and `TesseraIOS`, and hardens the macOS/iOS build scripts.
Beta 9 [reuses byte-identical App Intents link inputs](docs/specs/perf-hillclimb/beta-9.md) on repeated macOS builds.
It still generates metadata and signs the app on each build.
Beta 8 speeds up [repeated marking and dense search results](docs/specs/perf-hillclimb/beta-8.md).

Beta 7 lets idle I/O workers exit again. See the [upstream pin](docs/spec/16-upstream-tracking.md#beta-7-idle-worker-fix).

[Beta 6 measurements and reproduction steps](docs/specs/perf-hillclimb/beta-6.md)
cover document loading, the opt-in agent catalog, layout stability and test time.
The [formal model inventory](docs/formal/README.md) lists the workflows and their assumptions.

## What Tessera does (`1.0.0-beta.11`)

- **Commands:** 478 of Notepad++'s 480 main-menu commands are performed (57 by a Zed action, 421
  by Tessera code that follows Notepad++'s source). `View › View Current File in › IE` is adapted
  as **Browser** and opens the saved file in the user's default macOS browser; the updater's two
  items remain visible and disabled
  ([command-coverage.md](docs/spec/command-coverage.md)).
- **`config.xml`:** all 309 fields are read and written at v8.9.9's layout. 255 change what
  Tessera does, 44 have no meaning on macOS, and 10 change nothing in Notepad++ either or wait for
  the user ([02-formats/config.md](docs/spec/02-formats/config.md)).
- **Files:** saves go through `safe_save`, an atomic writer that never writes in place and is bound
  to the file that was read. Notepad++'s 46 code pages, its encoding detection, and CR-only or mixed
  line endings are kept byte for byte. Sessions, snapshots (off by default), backups,
  external-change questions and large-file mode follow Notepad++. Open and Save As have native
  encoding controls, and Save As also chooses line endings.
- **Editing and search:** Notepad++'s Find window, Find in Files and Projects with its Boost regex
  code, marks, the results panel and the incremental bar; brace, tag and smart highlighting;
  auto-completion; macros, Run commands and the Shortcut Mapper.
- **Window & appearance:** icon-only toolbar with overflow, menu items enabled and checked by
  document state, multi-line and vertical tabs, Ctrl+Tab switcher, `AppPosition`, multi-instance
  windows, macOS Light/Dark following or fixed XML themes, and Style Configurator using native macOS
  Fonts and Colors panels with per-style font metrics.
- **Languages and panels:** every language in Notepad++'s `langs.model.xml` coloured by Lexilla
  5.5.5, themes, Style Configurator and user-defined languages; Function List, Document List,
  Document Map, Folder as Workspace, Project Panels, Clipboard History and Character Panel;
  Preferences (24 pages) in any of Notepad++'s 95 `nativeLang` languages.
- **Plugins:** out-of-process sandboxed plugins over a JSON-RPC protocol
  ([ADR 0020](docs/adr/0020-out-of-process-plugins.md)); Windows plugin DLLs do not load.
- **macOS & Tessera power tools:** `tessera-cli` drives the running app over a user-only socket;
  `Tools › Tessera` (plus `Command Palette…` `⌥⌘P` and `Open File by Name…` `⌘⇧O` in the `Tessera`
  menu) adds Pattern Playground, Extract Matches, Process Lines Containing, Find & Select All,
  persistent Highlight Patterns, offline macOS `NSSpellChecker`, built-in Diff/Compare, Unix Text
  Filters, Zap Gremlins, Unicode/quote transforms, regex-keyed Sort/Deduplicate, CSV/TSV Columns,
  Canonize, Prefix/Suffix, Hard Wrap, Copy/Cut & Append, Paste & Match Indentation, Copy as Styled
  HTML/RTF, Hex Dump, transparent read-only `.gz`/`.bz2` viewing, Open Counterpart, auto-soft-wrap,
  and opt-in indent-only `.editorconfig` support. Quick Look previews sessions, Services open
  selected text or files, and Shortcuts exposes 8 sandboxed text-transform intents plus 3
  local-authenticated foreground document intents. `File › Rescued Documents` recovers discarded
  untitled text.
- **Local by default:** editing and search stay completely local. Asking `pi` or an ACP agent,
  opening a link, or launching a user command are the only actions that can reach external services.

## Agents Notes (`1.0.0-beta.11`)

`crates/agentnotes` is the companion app in this workspace for **macOS and Linux**: a Markdown
notes app on Tessera's engine with MiaoYan's library, editor and preview, Tessera's search and text
tools, Apple Notes import, zero-network HTML export, and sandboxed ACP agents (`sandbox-exec` on
macOS, `bwrap` on Linux) that read a vault snapshot and propose reviewable changes. See
[crates/agentnotes/AGENTS.md](crates/agentnotes/AGENTS.md) and [docs/SECURITY.md](docs/SECURITY.md).

```bash
crates/agentnotes/bundle.sh [--install]                           # macOS: Agents Notes.app
rustup run 1.100.0 cargo build --locked --release -p agentnotes   # Linux: target/release/agentnotes
```

## Build and check

Building and checking Tessera requires macOS, **Xcode 26+** with the **Metal Toolchain**
component (`xcodebuild -downloadComponent MetalToolchain`), **CMake**, Python 3.11+, and `rustup`
with Rust **1.100.0** (`rustup toolchain install 1.100.0`).

```bash
./build.sh            # release build of Tessera.app under ~/Library/Developer/Tessera/app
./build.sh --debug    # debug build
./build.sh --install  # also replace ~/Applications/Tessera.app
./build.sh --open     # also launch it
./init.sh             # format, lints, tests, sanitizers, release build, generated tables,
                      # vendored Zed check, sign args, diff check
./init.sh --app       # also assemble Tessera.app
./init.sh --app --formal --advisories
                      # full release verification (adds 160 formal checks and offline RustSec scan)
./init.sh --print-plan
./ios/build_ios.sh --all  # iOS Simulator tests and unsigned device build
```

Homebrew's `cargo` and `rustc` ignore `rust-toolchain.toml`, and `rustup run` leaves `PATH` as it
is. Both scripts source `tools/pinned_toolchain.zsh`, which puts the pinned toolchain's `rustc`,
`cargo-clippy` and `rustfmt` first and stops with the install command when it is missing. To run
cargo by hand, set the environment shown in [AGENTS.md](AGENTS.md). `TESSERA_BUILD_ROOT` moves
build products; the generated-table checks and Notepad++ oracle tests need a Notepad++ `v8.9.9`
reference clone in `.scratch/upstream/npp`.

## AI

Install `pi` (`bun add -g @earendil-works/pi-coding-agent` or npm) and configure a provider.
Tessera starts it on the first request with its tools off
([ADR 0012](docs/adr/0012-pi-over-rpc.md)). `TESSERA_PI=<path>` selects a custom binary. ACP agents
(`codex`, `gemini`, etc.) install and launch only on explicit user action inside an OS sandbox over
a run snapshot ([ADR 0022](docs/adr/0022-acp-agents.md)).

## Documentation & Community

- Specification: [docs/spec/](docs/spec/), starting at [00-overview.md](docs/spec/00-overview.md)
- Architecture Decision Records: [docs/adr/](docs/adr/) (stack in [ADR 0011](docs/adr/0011-rust-on-zed.md))
- Security policy & threat model: [SECURITY.md](SECURITY.md) and [docs/SECURITY.md](docs/SECURITY.md)
- Formal verification models: [docs/formal/](docs/formal/)
- Contributing & Code of Conduct: [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)

## Licenses & Attributions

Tessera and Agents Notes are licensed under [GPL-3.0-or-later](LICENSE). Notepad++ is © Don Ho and
contributors (GPL-3). Zed is © Zed Industries; `Cargo.lock` lists 104 Zed crates from the `v1.33.0`
tag and 17 GPUI crates from the revision it names, plus 10 vendored patched copies under `vendor/zed/`, each GPL-3.0-or-later or Apache-2.0
(documented in [docs/spec/portability-ledger.csv](docs/spec/portability-ledger.csv)). `pi` is ©
Earendil Works and runs as a separate program.
