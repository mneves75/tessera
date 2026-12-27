# RustSec advisories in `Cargo.lock`

Every advisory `cargo audit` reports against `Cargo.lock` has a verdict here, with the evidence for
it. All of them come in through Zed's crates, which Tessera pins at tag `v1.33.0` and bumps only
together ([16-upstream-tracking.md](../spec/16-upstream-tracking.md)). The threat model is the one
in [01-architecture.md](../spec/01-architecture.md), "Threat model": T1 to T4 in scope, O1 to O3
out of scope.

A verdict is one of:

- **not built**: the crate, or the code the advisory names, is not compiled for macOS.
- **not reachable**: the vulnerable API or feature is not used on any path Tessera runs.
- **out of scope**: reaching it needs O1 or O2 of the threat model.
- **low impact**: an attacker of T1 to T4 can reach it, no fixed version can be used yet, and the row
  says the worst it does, which is neither loss nor disclosure of data.
- **reachable**: an attacker of T1 to T4 can reach it, and it does more than that.
- **undecided**: the source did not settle it.

No advisory is reachable or undecided at the date below.

"Why it is here" comes from this command, run in the repository root:

```zsh
rustup run 1.100.0 cargo tree --locked --offline --workspace --target aarch64-apple-darwin \
	-e normal,build -i <crate>@<version> --depth 3
```

For a crate only Agents Notes on Linux builds, the target is `x86_64-unknown-linux-gnu`.

Zed's sources are read at tag `v1.33.0`: the vendored crates under `vendor/zed/`, the others in
the reference clone `.scratch/upstream/zed`. Third-party crates are read in `~/.cargo/registry`
at the locked version.

## Vulnerabilities

Beta 12's dependency update resolved 55 of the 57 advisories this file used to rule on. Their rows
and their ids in `.cargo/audit.toml` are gone, so a downgrade fails the check; the old verdicts are
in this file's history. `libsqlite3-sys` stays at 0.30.1 because Zed's root manifest requires it.

| Advisory | Crate | Why it is here | Verdict | Evidence |
|---|---|---|---|---|
| RUSTSEC-2026-0459 (SQLite returns uninitialized page-cache memory for a crafted database and `-wal` pair) | libsqlite3-sys 0.30.1 | `sqlez` → `db`, `workspace` → `tessera`: Zed's state database | out of scope (O1) | The only database Tessera opens is Zed's own, in `paths::database_dir()` = `<data>/db` (`.scratch/upstream/zed/crates/paths/src/paths.rs:258-261`). `<data>` is `~/Library/Application Support/Tessera/zed` (`crates/tessera/src/main.rs`, `folders`), inside the user's 0700 `~/Library`. Planting a crafted database and `-wal` there takes a process of the same user (O1); another local user (T3) cannot write there, and no file the user opens (T1) is opened as a database. Agents Notes opens the same database in its own data folder (`crates/agentnotes/src/main.rs`), under the same conditions. |
| RUSTSEC-2026-0724 (one message with an unknown header field makes `zbus` stop reading from the bus) | zbus 5.19.0 | `gpui_linux`, `ashpd` 0.13, `accesskit_unix` → `agentnotes`, Linux only | low impact | No 5.x release has the fix, and GPUI's own manifest asks for this one. The 6.x copy (`oo7`, `notify-rust`) is at 6.9.0, which has it; the ignore is by advisory, so it would also hide a downgrade of that copy. Tessera is macOS only and has neither. On the session bus, the sender is a process of the same user (O1). On the system bus, which another local user (T3) can reach, GPUI only listens for sleep and for the power mode (`gpui_linux/src/linux/platform.rs:264,618`). Cutting that off stops those notices until the app restarts: GPUI then keeps the frame rate of the last power mode it heard (`vendor/zed/gpui/src/window.rs:1678`), so the app draws more often than a low-power mode asks, or less often than it could. No note is read or saved over D-Bus. |

## Unsound

| Advisory | Crate | Why it is here | Verdict | Evidence |
|---|---|---|---|---|
| RUSTSEC-2026-0253 (use-after-free in `LruCache::pop` when a key's `Drop` panics) | lru 0.16.4 | `language_core` → `language`, `grammars` → `tessera` | not reachable | The only caches are keyed by `TextHighlightKey` (a `u64` and a `usize`) and by `usize` (`crates/language_core/src/highlight_cache.rs:21-24,138,177`), whose drops cannot panic. |

## Unmaintained

No fix is pending for these; they leave with a Zed bump. No locked version is yanked.

- RUSTSEC-2026-0543 chrono 0.4.46, RUSTSEC-2026-0542 humantime 2.4.0, RUSTSEC-2024-0436 paste
  1.0.15, RUSTSEC-2025-0134 rustls-pemfile 2.2.0, RUSTSEC-2026-0192 ttf-parser 0.25.1,
  RUSTSEC-2026-0371 zbus_names 4.3.5, RUSTSEC-2026-0370 zvariant 5.15.1, RUSTSEC-2026-0372
  zvariant_derive 5.15.1.

## Record

- Date: 2026-12-27, for 1.0.0-beta.13.
- Command: cargo audit --file Cargo.lock --no-fetch. 0 unignored vulnerabilities and 8 allowed
  warnings, all unmaintained, among 1,287 locked packages. Without the ignore list it reports only
  the three rows above and those eight.
- Advisory database: ~/.cargo/advisory-db at a2b2d223 (2026-12-27), checked offline.
- Rule: a new advisory gets a row here before its id goes into .cargo/audit.toml.
- Not covered: the vendored C and C++ (crates/lexilla/upstream, crates/npp_regex/upstream and
  crates/uchardet/upstream) are not crates, and cargo audit does not see them.
