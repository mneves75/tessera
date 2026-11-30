# Tessera

A native macOS text editor compatible with Notepad++ v8.9.9 (working name; GPL-3).

Tessera is a Rust app built on [Zed](https://github.com/zed-industries/zed)'s editor and workspace
crates (v1.28.1), with Notepad++'s menu bar and behavior on top, and AI requests through
[pi](https://pi.dev). It reads and writes Notepad++'s settings, themes, user-defined languages,
shortcuts, macros and sessions, and edits, searches and converts encodings as Notepad++ does.

## What it does today (0.7.0)

- **Commands:** 478 of Notepad++'s 480 main-menu commands are performed (58 by a Zed action, 420
  by Tessera code that follows Notepad++'s source). `View › View Current File in › IE` is adapted
  as **Browser** and opens the saved file in the user's default macOS browser; the updater's two
  items remain visible and disabled
  ([command-coverage.md](docs/spec/command-coverage.md)).
- **`config.xml`:** all 309 fields are read and written at v8.9.9's layout. 255 change what
  Tessera does, 44 have no meaning on macOS, and 10 change nothing
  in Notepad++ either or wait for the user ([02-formats/config.md](docs/spec/02-formats/config.md)).
- **Files:** saves go through an atomic writer that never writes in place and is bound to the
  file that was read. Notepad++'s 46 code pages, its encoding detection, and CR-only or mixed
  line endings are kept byte for byte. Sessions, snapshots (off by default), backups,
  external-change questions and large-file mode follow Notepad++. Open and Save As have native
  encoding controls. Save As also chooses line endings. Save can ask before a lossy conversion
  or an overwrite after the file changed on disk.
- **Editing and search:** Notepad++'s Find window, Find in Files and Projects with its Boost regex
  code, marks, the results panel and the incremental bar; brace, tag and smart highlighting;
  auto-completion; macros, Run commands and the Shortcut Mapper.
- **Window:** An icon-only toolbar with overflow, menu items enabled and checked by document state, multi-line
  and vertical tabs, the Ctrl+Tab switcher, `AppPosition` and multi-instance windows.
- **Appearance:** Follow macOS with Zed's One Light and One Dark, or select a fixed appearance
  and an XML theme. Style Configurator uses the macOS Fonts and Colors panels for live previews.
  The editor respects each lexer style's font size, including caret placement, tabs, and wrapping.
- **Languages and panels:** every language in Notepad++'s `langs.model.xml` coloured by its
  Lexilla, themes, the Style Configurator and user-defined languages; Function List, Document
  List, Document Map, Folder as Workspace, Project Panels, Clipboard History and the Character
  Panel; Preferences with its 24 pages, in any of Notepad++'s 95 nativeLang languages.
  Preferences searches localized control labels, and the Document Map previews inactive tabs.
- **Plugins** run out of process in a sandbox over a JSON-RPC protocol
  ([ADR 0020](docs/adr/0020-out-of-process-plugins.md)); Windows plugin DLLs do not load.
- **macOS & Tessera power tools:** the app and `tessera-cli` take Notepad++'s command-line flags
  and add `tessera results`, `tessera find`, and `tessera diff`; `tessera-cli` drives the running
  app over a user-only socket, standard input included. `Tools › Tessera` (plus `Command Palette…`
  `⌥⌘P` and `Open File by Name…` `⌘⇧O` in the `Tessera` menu) adds Pattern Playground, Extract
  Matches, Process Lines Containing, Find & Select All, persistent Highlight Patterns, offline
  macOS `NSSpellChecker`, built-in Diff/Compare, Unix Text Filters, Zap Gremlins, Unicode/quote
  transforms, regex-keyed Sort/Deduplicate, CSV/TSV Columns, Canonize, Prefix/Suffix, Hard Wrap,
  Copy/Cut & Append, Paste & Match Indentation, Copy as Styled HTML/RTF, Hex Dump, transparent
  read-only `.gz`/`.bz2` viewing, Open Counterpart, auto-soft-wrap for long lines, and opt-in
  indent-only `.editorconfig` support. Quick Look previews sessions, Services open selected text or
  files, and Shortcuts exposes 8 sandboxed text-transform intents plus 3 local-authenticated
  foreground document intents. File › Rescued Documents recovers discarded untitled text. The AI
  panel asks pi, and an opt-in agent mode lets pi read and propose edits to open documents
  ([ADR 0021](docs/adr/0021-agent-cli-and-agent-mode.md)). The same panel runs Codex or Gemini,
  found on `PATH`, over ACP in an OS sandbox, and their edits come back as proposals
  ([ADR 0022](docs/adr/0022-acp-agents.md)).
- Tessera keeps editing and search local. Asking pi or an agent, opening a link or launching a
  command can contact an external service.

## Agents Notes

`crates/agentnotes` is a second app in this workspace, for macOS and Linux: a Markdown notes app
on Tessera's engine with MiaoYan's library, editor and preview, Tessera's search and text tools,
an Apple Notes import, and ACP agents that read a snapshot of the vault inside an OS sandbox and
propose changes the user applies or undoes. Its rules are in
[crates/agentnotes/AGENTS.md](crates/agentnotes/AGENTS.md) and its security model in
[docs/SECURITY.md](docs/SECURITY.md).

```bash
crates/agentnotes/bundle.sh [--install]          # macOS: Agents Notes.app; --install replaces ~/Applications/Agents Notes.app
rustup run 1.98.1 cargo build --locked --release -p agentnotes   # Linux: target/release/agentnotes
```

The [changelog](CHANGELOG.md) lists the changes and the known gaps; the
[roadmap](docs/spec/15-roadmap.md) lists the milestones.

## Build and check

Building and checking Tessera requires macOS, Xcode's command-line tools, Python 3.11 or later,
and rustup with Rust 1.98.1 (`rustup toolchain install 1.98.1`).

```bash
./build.sh            # release build of Tessera.app under ~/Library/Developer/Tessera/app
./build.sh --debug    # debug build
./build.sh --install  # also replace ~/Applications/Tessera.app
./build.sh --open     # also launch it
./init.sh             # every check: format, lints, tests, release build, generated tables,
                      # vendored Zed, sign args, diff check; results in tests.json
./init.sh --app       # also assemble Tessera.app
./init.sh --app --formal --advisories
                      # full release checks, including the TLA+ models and offline RustSec scan
./init.sh --print-plan
```

Homebrew's `cargo` and `rustc` ignore `rust-toolchain.toml`, and `rustup run` leaves `PATH` as it
is. Both scripts source `tools/pinned_toolchain.zsh`, which puts the pinned toolchain's `rustc`,
`cargo-clippy` and `rustfmt` first and stops with the install command when it is missing. To run
cargo by hand, set the same environment as [AGENTS.md](AGENTS.md) shows. `TESSERA_BUILD_ROOT`
moves the build products; the generated-table checks and Notepad++'s oracle tests need the
Notepad++ v8.9.9 clone in the main checkout's `.scratch/upstream/npp`.
`init.sh` retains failed check logs in the build root and prints their paths.
`build.sh` refuses a build root, `app`, `apple` or Cargo target folder that another user owns or
can write, and stages each bundle in a fresh `mktemp -d` folder.

## AI

Install pi (`bun add -g @earendil-works/pi-coding-agent`, or npm) and set up a provider in pi.
Tessera starts it on the first request with its tools off
([ADR 0012](docs/adr/0012-pi-over-rpc.md)). `TESSERA_PI=<path>` picks a pi other than the one on
your login shell's `PATH`.

## More

- Spec: [docs/spec/](docs/spec/), starting at [00-overview.md](docs/spec/00-overview.md)
- Decisions: [docs/adr/](docs/adr/), the stack in [ADR 0011](docs/adr/0011-rust-on-zed.md)
- The Swift build (0.2.x, Scintilla and Notepad++'s own engine) was archived in
  `archive/swift/` and removed in 0.6.0; see tag `v0.5.0`.

Notepad++ is © Don Ho and contributors, GPL-3. Zed is © Zed Industries; `Cargo.lock` lists 123
Zed crates (119 from the v1.28.1 tag and 10 vendored copies), each GPL-3.0-or-later or Apache-2.0
(two declare it only by a `LICENSE-GPL` file). pi is © Earendil Works and runs as a separate
program.
