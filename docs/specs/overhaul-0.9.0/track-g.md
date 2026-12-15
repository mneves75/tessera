# Track G — deepen the modules where change concentrates (ticket 06)

Branch `overhaul/ticket-06` from `overhaul/0.9.0` at `59148c57`. Method: Matt Pocock's
`improve-codebase-architecture` and `codebase-design` (module, interface, depth, seam, adapter,
leverage, locality; the deletion test). The CHANGELOG 0.8.0 "Simplification & codebase reduction"
items are not redone.

## Scope

Recent churn (`git log --since=2026-11-27 --name-only -- crates`) concentrates in crates other
tickets own: `notes_core`, `run_workspace`, `safe_save` durability (ticket 13), and the Agents
Notes and agent-panel views (ticket 07). The survey therefore takes the brief's hot spots in the
app: `crates/tessera/src/{documents,main,menus,fs,lifecycle}.rs`, `commands/{mod,edit}.rs`, and
`npp_core/src/formats/config.rs`, plus every place the candidates reach.

Tools: a dependency-reference scan (each `[dependencies]`/`[dev-dependencies]` name against its
crate's `.rs` files; neither `cargo machete` nor `cargo udeps` is installed), a forwarding-function
scan (functions whose body is one call to another path), a 6-line normalized clone detector over
non-test code, and reading.

## Candidates

### 1. One Eol terminator mapping — Strong (implemented)

- **Files:** `npp_core/src/doc.rs` (`Eol::as_str`, private), `npp_core/src/summary.rs` (`view`),
  `tessera/src/commands/mod.rs` (`document_eol`).
- **Problem:** the `Eol → "\r\n" / "\r" / "\n"` mapping is written three times; `Eol` already owns
  it but keeps it private, so two callers re-derive it.
- **Solution:** make `Eol::as_str` public and call it from both.
- **Benefit:** locality — the terminator bytes of an EOL mode live once, on the type that names the
  mode. Leverage — every caller gets it for one method.

### 2. Pass-through wrappers in `commands/mod.rs` — Strong (implemented)

- **Files:** `tessera/src/commands/mod.rs`, `commands/view.rs`, `commands/macros.rs`.
- **Problem:** `space_and_tab_shown`, `recording` and `recorded_steps` are one-line forwards to a
  submodule function. Deletion test: deleting them moves no complexity anywhere; the module already
  re-exports its other submodule functions with `pub(crate) use`.
- **Solution:** re-export the submodule functions instead.
- **Benefit:** a smaller `commands` interface to read (three function bodies and doc comments
  become re-export lines); no behaviour in between to keep in sync.

### 3. One "Tessera performs it" classifier in `menus.rs` — Strong (implemented)

- **Files:** `tessera/src/menus.rs` (`performs_own`, `reach`), `tessera/src/commands/mod.rs`
  (`handles`), `tessera/src/highlight.rs` (a test).
- **Problem:** `performs_own` and `reach` each enumerate the same five ways Tessera's own code
  performs a command (the module table, `SAVED`, three named commands, a language pick, a format
  conversion). Adding a path means editing both lists, and nothing but a test keeps them in step;
  ADR 0021's guarantee that `tessera-cli run` classifies everything Tessera performs depends on it.
- **Solution:** a private `own_reach(id)` holds the one list and its `Reach`; `reach` returns the
  Zed classification for a Zed-performed command and `own_reach` otherwise; `performs_own` is
  `own_reach(id).is_some()`. Since every arm of `own_reach` that matches returns `Some`, this is
  exactly the old `performs_own`. `commands::handles` (a `reach(name).is_some()` wrapper) loses its
  last non-test caller and goes.
- **Benefit:** locality — a new Tessera-performed path is classified where it is recognised, so it
  can no longer be performed but unclassified (or classified but not performed).

### 4. One "front window" lookup — Strong (implemented)

- **Files:** `tessera/src/panels/mod.rs`, `fs.rs`, `commands/file.rs`, `plugins.rs`,
  `documents/large_file.rs`, `tessera_tools.rs`.
- **Problem:** six byte-for-byte copies of "the active window's `MultiWorkspace`, else the first
  window that has one". One of them (`panels::front_window`) is already a function, private.
- **Solution:** one `crate::active_or_first_window` in `main.rs`, called from the six sites. The
  name differs on purpose from the two private `front_window`s in `launch_flags.rs` (first window
  only) and `cli_server.rs` (window-stack order), whose semantics differ and stay as they are.
- **Benefit:** locality — which window a prompt or panel goes to when no window is active is decided
  once. Leverage — call sites shrink from eight lines to one.

### 5. Open documents across windows — Worth exploring (not implemented)

- **Files:** `tessera/src/agent.rs` (`open_documents`), `cli_server.rs` (`open_documents`).
- **Problem:** both walk panes and items, keep singleton buffers and dedupe; they differ in scope
  (one workspace vs every window in stack order) and in the name (title vs absolute path).
- **Why not now:** a shared module needs two parameters (scope, naming), so the interface would be
  nearly as wide as the two implementations; depth gain is small.

### 6. "Every workspace of every window" iteration — Worth exploring (not implemented)

- **Files:** `documents.rs` (`editors_of`, `close_everywhere`), `documents/external_change.rs`
  (`check_all`), `recent.rs`, `edge.rs`, `lifecycle.rs`, `main.rs`, `find_in_files.rs`.
- **Problem:** the `cx.windows()` → `downcast::<MultiWorkspace>` → `workspaces()` walk recurs, but
  each site needs a different borrow (read vs update with a `Window`), so a single helper needs
  both a read and an update variant.
- **Why not now:** two of the sites sit on the ADR 0015 close path (`close_everywhere`), which
  needs a failing test first for any change; the gain does not pay for that risk this release.

### 7. Reveal/open the path under the caret — Speculative (not implemented)

- **Files:** `tessera/src/commands/edit.rs` (`reveal_selected_path`, `open_selected_path`).
- **Problem:** the two share their first ten lines and differ in `Want` and completion.
- **Why not:** two adapters with different completions; a shared function needs a closure
  parameter and saves about ten lines.

## Rejected

- **Plugin command allowlist vs `edit::STAYS_IN`** (clone detector hit): `plugins::PLUGIN_COMMANDS`
  is a curated security allowlist (red team P1), a deliberate subset; deriving it would couple
  plugin reach to editor classification.
- **`npp_core::formats::config::Config`:** already deep (`parse`, `value`, `set`, `to_bytes` over a
  large table); nothing to deepen.
- **`fs.rs`, `documents.rs` save identity, `lifecycle.rs`:** the save writer seam (ADR 0018) and the
  unsaved-work lifecycle (ADR 0015). No candidate there met "behaviour fully covered and
  identical"; restructuring them is not worth the risk without a design reason.
- **Unused dependencies:** none. The three scan hits are load-bearing: `md-5` is imported as `md5`
  (`npp_core/src/hash.rs`); `tessera`'s `remote_connection` and `tessera_features`' `util`
  dev-dependencies exist to turn on test features (each commented in its `Cargo.toml`).
- **Dead code:** `tessera` is a binary crate and the gate runs clippy with `-D warnings`, so an
  unreferenced item already fails it; the cold `cargo build --workspace --all-targets` printed no
  `dead_code` warning. The remaining `allow(dead_code)` sites are test-only adapters
  (`find_misspelled_ranges`'s test stub and similar).

## Results

| Candidate | Commit | Lines (+/−, net) | Interface |
|---|---|---|---|
| 1. `Eol::as_str` | `97e9361e` | +4 / −11, −7 | `Eol::as_str` public; two private re-derivations gone |
| 2. `commands` re-exports | `218ea4ca` | +5 / −19, −14 | three wrapper functions become re-exports (`space_and_tab_shown`, `recording`, test-only `recorded_steps`) |
| 3. `menus::own_reach` | `58422965` | +11 / −16, −5 | `commands::handles` removed; `performs_own` and `reach` share one private classifier |
| 4. `active_or_first_window` | `d5e25ff4` | +23 / −56, −33 | six copies and the private `panels::front_window` become one `crate::active_or_first_window` |
| Total | | +43 / −102, **−59** | 4 functions fewer in the `commands`/`panels` interfaces, 1 shared helper added |

Baseline on `59148c57` before any edit: `cargo test --locked -p npp_core -p tessera`, 1763 passed,
0 failed. After the merge of `origin/overhaul/0.9.0` (`cafbea22`, ticket 13): the same command,
1759 passed and 2 failed under load averages of 65–95. Both failures pass alone, twice each, and
the touched modules' 654 tests pass together; the details are in ticket 06's comment.
