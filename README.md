# Tessera

A native macOS text editor compatible with Notepad++ v8.9.9 (working name; GPL-3).

Since 0.3.0 Tessera is a Rust app built on [Zed](https://github.com/zed-industries/zed)'s editor and
workspace crates (v1.28.1), with Notepad++'s menu bar and behavior on top, and AI requests through
[pi](https://pi.dev). It aims to read and write Notepad++'s settings, themes, user-defined
languages, shortcuts and sessions, and to behave the same way when you edit, search and convert
encodings.

Status: 0.4.0 adds the first command wave (191 of Notepad++'s 480 commands performed) to 0.3.0's
walking skeleton (M0): open, edit and save through an atomic writer that
never writes in place, Notepad++'s full menu bar (commands not yet performed are shown disabled;
[command-coverage.md](docs/spec/command-coverage.md) counts them), line ending and encoding in the
status bar, and *Plugins > AI > Ask pi…*. Nothing reaches the network unless you ask pi. Encodings
and line endings at Notepad++ parity are next (M1). See the [changelog](CHANGELOG.md) and the
[roadmap](docs/spec/15-roadmap.md).

The Swift build (0.2.x, Scintilla and Notepad++'s own engine) is archived in
[archive/swift/](archive/swift/) and still builds there.

- Spec: [docs/spec/](docs/spec/), starting at [00-overview.md](docs/spec/00-overview.md)
- Decisions: [docs/adr/](docs/adr/), the stack in [ADR 0011](docs/adr/0011-rust-on-zed.md)
- Build: `./build.sh --open` (rustup with Rust 1.98.1, macOS 12+); every check: `./init.sh`
- AI: install pi (`bun add -g @earendil-works/pi-coding-agent` or npm) and set up a provider in
  pi; Tessera starts it on the first request with its tools off ([ADR 0012](docs/adr/0012-pi-over-rpc.md)).
  `TESSERA_PI=<path>` picks a pi other than the one on your login shell's `PATH`

Notepad++ is © Don Ho and contributors, GPL-3. Zed is © Zed Industries; the 119 Zed crates Tessera
links are GPL-3.0-or-later or Apache-2.0 (two declare it only by a `LICENSE-GPL` file). pi is © Earendil Works and runs as a separate program.
