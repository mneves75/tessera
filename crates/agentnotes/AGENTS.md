# AGENTS.md — Agents Notes

Agents Notes is a Markdown notes app on Tessera's engine: MiaoYan's library, editor and preview,
Tessera's search, text tools and panels, and ACP agents. It runs on macOS and Linux. The root
`AGENTS.md` still applies; this file overrides it where the two differ. The plan, map and tickets
live in `docs/specs/agentnotes/`.

## Commands

`agentnotes` is a binary crate: test it with `cargo test -p agentnotes <filter>`, never `--lib`.
Run every test with `--locked`; an unlocked run can rewrite `Cargo.lock`.

```bash
C="-p agentnotes -p tessera_features -p safe_save -p npp_core -p npp_regex -p run_workspace -p notes_core -p agent_panel"
rustup run 1.100.0 cargo test --locked $C                                # the Linux packages
rustup run 1.100.0 cargo clippy --locked $C --all-targets -- -D warnings
crates/agentnotes/bundle.sh [--install]                                 # macOS: Agents Notes.app
```

## Rules

- **MiaoYan is the behavior reference.** A behavior that follows MiaoYan cites its source
  (`tw93/MiaoYan`, tag `V4.12.0`, `path:line`) in `docs/specs/agentnotes/`. The root's Notepad++
  citation rule covers only the Tessera features Agents Notes reuses.
- **Two platforms.** Platform code sits behind `cfg(target_os = "macos")` and
  `cfg(target_os = "linux")`, with both sides written in the same change. `tessera`, `pi_rpc`, `plugin_rpc`
  and `tessera_cli` build only on macOS, so Linux checks name their packages with `-p`.
- **Interface text is pt-BR.** HTML export stays self-contained and script-free. Reserve
  the image's displayed aspect ratio only when the header and orientation establish it.
  Test with synthetic notes containing wide code, delayed images and a footnote link.
- **Every note byte goes to disk through `safe_save`,** as in Tessera. An agent's changes reach the
  vault only through `run_workspace`'s apply, after the user taps Aplicar.
- **Agents run inside the OS sandbox** from `agent_panel` (`sandbox-exec` on macOS, `bwrap` on
  Linux). In that sandbox the run's snapshot is the only user data the agent can read. A change to the
  sandbox profile, the permission policy or the install host list ships with a test that fails
  first.
- **Real notes stay on the owner's machines.** Fixtures and test vaults are synthetic. Real notes,
  `~/AgentNotes` and the Apple Notes import's output stay out of commits, logs, test output and any
  delegate's prompt. The import reports counts and hashes only.
