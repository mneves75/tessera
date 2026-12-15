# RustSec advisories in `Cargo.lock`

Every advisory `cargo audit` reports against `Cargo.lock` has a verdict here, with the evidence for
it. All of them come in through Zed's crates, which Tessera pins at tag `v1.31.0` and bumps only
together ([16-upstream-tracking.md](../spec/16-upstream-tracking.md)). The threat model is the one
in [01-architecture.md](../spec/01-architecture.md), "Threat model": T1 to T4 in scope, O1 to O3
out of scope.

A verdict is one of:

- **not built**: the crate, or the code the advisory names, is not compiled for macOS.
- **not reachable**: the vulnerable API or feature is not used on any path Tessera runs.
- **out of scope**: reaching it needs O1 or O2 of the threat model.
- **reachable**: an attacker of T1 to T4 can reach it.
- **undecided**: the source did not settle it.

No advisory is reachable or undecided at the date below.

"Why it is here" comes from this command, run in the repository root:

```zsh
rustup run 1.100.0 cargo tree --locked --offline --workspace --target aarch64-apple-darwin \
	-e normal,build -i <crate>@<version> --depth 3
```

Zed's sources are read at tag `v1.31.0`: the vendored crates under `vendor/zed/`, the others in
the reference clone `.scratch/upstream/zed`. Third-party crates are read in `~/.cargo/registry`
at the locked version.

## Vulnerabilities

Tessera 0.4.1 updates `url` from 2.5.7 to 2.5.9 to resolve
[RUSTSEC-2026-0592](https://github.com/RustSec/advisory-db/blob/d1fe6ac3eba823a3515e849045f36dc34543885d/crates/url/RUSTSEC-2026-0592.md).
The resolution also updates `form_urlencoded` to 1.2.3. The RustSec scan at database revision
`d1fe6ac3e` reported zero unignored vulnerabilities after the update.

| Advisory | Crate | Why it is here | Verdict | Evidence |
|---|---|---|---|---|
| RUSTSEC-2026-0459 (SQLite returns uninitialized page-cache memory for a crafted database and `-wal` pair) | libsqlite3-sys 0.30.1 | `sqlez` → `db`, `workspace` → `tessera`: Zed's state database | out of scope (O1) | The only database Tessera opens is Zed's own, in `paths::database_dir()` = `<data>/db` (`.scratch/upstream/zed/crates/paths/src/paths.rs:258-261`). `<data>` is `~/Library/Application Support/Tessera/zed` (`crates/tessera/src/main.rs`, `folders`), inside the user's 0700 `~/Library`. Planting a crafted database and `-wal` there takes a process of the same user (O1); another local user (T3) cannot write there, and no file the user opens (T1) is opened as a database. |
| RUSTSEC-2026-0433 (quadratic parsing of nested image wikilinks) | pulldown-cmark 0.13.4 | `markdown` → `editor`, `project`, `workspace`; `merman-render` → `mermaid_render` → `markdown` | not reachable | Both advisories need `Options::ENABLE_WIKILINKS`. Zed's parser passes `PARSE_OPTIONS` (`crates/markdown/src/parser.rs:12-22`, no wikilinks), with only `ENABLE_YAML_STYLE_METADATA_BLOCKS` added at `:296-298`; `:296` and `:314` are its only `Parser::new_ext` calls. `ENABLE_WIKILINKS` appears only in the test module, as an unwanted option (`:1047-1050`). `merman-render` passes tables, strikethrough and task lists only (`src/text/markdown.rs:296-300`). These are the only two dependents. |
| RUSTSEC-2026-0414 (exponential event growth with wikilinks) | pulldown-cmark 0.13.4 | as above | not reachable | As above. |
| RUSTSEC-2026-0195 (`NsReader` unbounded namespace allocation) | quick-xml 0.30.0 | not in the macOS graph (an X11 dependency of `gpui`) | not built | The command prints "nothing to print". Tessera's own XML reading in `npp_core` uses quick-xml 0.41.0. |
| RUSTSEC-2026-0194 (quadratic duplicate-attribute check) | quick-xml 0.30.0 | as above | not built | As above. |
| RUSTSEC-2023-0071 (Marvin timing side channel in RSA decryption) | rsa 0.9.10 | `rpc` → `client`, `editor`, `language`, `project`, `workspace` → `tessera` | not reachable | `rsa` is used only by `crates/rpc/src/auth.rs:4-6,36`, the key pair of Zed's sign-in to its collaboration server. Tessera never signs in: no code in `crates/` calls `sign_in` or `authenticate`, and `crates/tessera/src/keymap-base.json` binds neither the command palette nor `client::SignIn`. A connection would also fail first: Tessera's HTTP client is `BlockedHttpClient` (`crates/tessera/src/main.rs:164`), which refuses every request (`crates/http_client/src/http_client.rs:388-410`), and the server address comes from an HTTP request (`crates/client/src/client.rs:1300-1308`). |
| RUSTSEC-2026-0422 (typed functions with `i31` or `nullref` arguments may panic) | wasmtime 48.0.7 | `wasmtime-c-api-impl` → `tree-sitter` (its `wasm` feature) → `language`, `languages`, `grammars` → `tessera` | not reachable | Every wasmtime advisory here needs a WebAssembly module loaded and run. Zed gives each parser an empty `WasmStore` (`vendor/zed/language/src/language.rs:139-158`, the store at `:146`, engine at `:170-172`); a module is loaded only for a grammar registered as a `.wasm` file (`vendor/zed/language/src/language_registry.rs:951-969`, the `AvailableGrammar::Unloaded` arm). Only `register_wasm_grammars` (`:552-567`) registers one, and its only caller is `crates/language_extension/src/language_extension.rs:44`, which is not in Tessera's graph (`cargo tree -i language_extension` matches no package). Tessera's grammars are native (`register_native_grammars`, `:540-547`), and `rg -n 'wasmtime|WasmStore|register_wasm' crates` finds nothing. Tessera's plugins are child processes, not WebAssembly ([ADR 0020](../adr/0020-out-of-process-plugins.md)). |
| RUSTSEC-2026-0423 (cross-engine type confusion with host-created struct types) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0424 (unchecked memory use transferring borrowed resources between components) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422; tree-sitter also loads core modules, not components. |
| RUSTSEC-2026-0566 (`wasmtime-wasi`: memory growth through empty writes to `AsyncWriteStream`) | wasmtime 48.0.7 | as above | not built | The flaw is in `wasmtime-wasi`, which is not in `Cargo.lock` (`cargo tree -i wasmtime-wasi` matches no package). |
| RUSTSEC-2026-0567 (abort in builds without the `threads` feature) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0568 (stale GC heap base pointer lets a guest abort the host) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0569 (panic in `Caller::get_module_export` outside WebAssembly) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0570 (abort in builds without the `gc` feature) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0571 (`wasmtime-wasi-http`: heap growth through empty body writes) | wasmtime 48.0.7 | as above | not built | The flaw is in `wasmtime-wasi-http`, which is not in `Cargo.lock`. |
| RUSTSEC-2026-0572 (panic when a component cancels a stream copy on the wrong end) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0573 (abort when a GC heap reservation is not page-aligned) | wasmtime 48.0.7 | as above | not reachable | As for RUSTSEC-2026-0422. |
| RUSTSEC-2026-0633 (memory corruption instantiating non-exported component module) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0634 (Cranelift spillslot offsets wrap for very large function frames) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0635 (incorrect state on partial writes and cancellation can panic host) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0636 (call hook error in `table.grow` segfaults host) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0637 (Cranelift jump offsets could overflow at extreme ends of ranges) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0638 (fuel amplification via Cranelift LICM) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0639 (Wasm bulk memory operations lack Spectre guards) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0640 (invalid roots from struct/array downcasts on `OwnedRooted`/`ManuallyRooted`) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0641 (stale exit FP in `resource.drop` lets guest segfault host via call hooks) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0642 (stale stack limit on cross-thread re-entry allows guest stack overflow) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar is ever loaded. |
| RUSTSEC-2026-0643 (guest can panic host after host resource destructor swallows a trap) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0646 (component self-instantiation with resources may panic) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0647 (panic from reusing subtask id from canceled task) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0648 (lists of zero-sized types consume no hostcall fuel) | wasmtime 48.0.10 | as above | not reachable | As for RUSTSEC-2026-0422: no `.wasm` grammar or component is ever loaded. |
| RUSTSEC-2026-0391 (data from an abandoned stream leaks into the next on a reused context) | zstd 0.13.3 | `rpc` → `client`, `language`, `project`, …; `include-flate-compress` → `include-flate` → `rust-embed` → `util`, `grammars` | not reachable | The affected functions are `stream::raw::Encoder::with_context` and `Decoder::with_context`. Zed's `rpc` calls only `stream::encode_all` and `stream::copy_decode` (`crates/rpc/src/message_stream.rs:54,88`), which make a new context each call (`zstd-0.13.3/src/stream/functions.rs:17-36`); `include-flate` uses `zstd::Decoder` (`include-flate-compress-0.3.4/src/lib.rs:28-31`) on bytes embedded at build time. Nothing in the graph reuses a context. `rpc`'s stream also carries only a collaboration connection, which Tessera never makes (RUSTSEC-2023-0071). |
| RUSTSEC-2026-0403 (uninitialized memory when streaming decompression of a legacy frame fails) | zstd-safe 7.3.0 | under `zstd`, as above | not reachable | Only `zstd::stream::write::Decoder` exposes it; the advisory says `read::Decoder` and `decode_all` are not affected. `copy_decode` uses `read::Decoder` (`zstd-0.13.3/src/stream/mod.rs:21`, `functions.rs:22`), and so does `include-flate`. |
| RUSTSEC-2026-0398 (`Seekable::decompress` sets a length past capacity) | zstd-safe 7.3.0 | as above | not built | The `seekable` feature is off: `cargo tree -e features -i zstd-safe@7.3.0` lists only `arrays`, `legacy`, `std` and `zdict_builder`. |
| RUSTSEC-2026-0410 (WebAssembly allocator shim corrupts memory) | zstd-sys 2.0.16+zstd.1.5.7 | under `zstd-safe`, as above | not built | The advisory is limited to `arch = ["wasm32"]`; Tessera builds for `aarch64-apple-darwin`, where the shim is not compiled. |

## Unsound

| Advisory | Crate | Why it is here | Verdict | Evidence |
|---|---|---|---|---|
| RUSTSEC-2026-0574, -0575, -0576, -0578, -0579, -0580, -0581, -0582 | heapless 0.9.2 | `gpui`, `rope`, `sum_tree` → `editor`, `workspace`, … | not reachable | They concern `SortedLinkedList`, `spsc`, `IndexMap`, `Deque` and the pools. Zed uses only `heapless::Vec` and `heapless::String` (`crates/rope/src/rope.rs:7`, `crates/rope/src/chunk.rs:3`, `crates/sum_tree/src/sum_tree.rs:7`, `crates/sum_tree/src/cursor.rs:2`, `crates/gpui/src/profiler/actions.rs:14`); `rope`, `sum_tree` and `gpui` are its only dependents. |
| RUSTSEC-2026-0577 (a panicking `Drop` breaks invariants, `vec::IntoIter::drop` among them) | heapless 0.9.2 | as above | not reachable | It needs an element whose `Drop` panics. The elements are Zed's own types (`sum_tree` items and summaries, `SumTree` children, `ActionTiming` at `crates/gpui/src/profiler/actions.rs:150-154`); no T1 to T4 attacker supplies a `Drop` implementation. |
| RUSTSEC-2026-0253 (use-after-free in `LruCache::pop` when a key's `Drop` panics) | lru 0.16.4 | `language_core` → `language`, `grammars` → `tessera` | not reachable | The only caches are keyed by `TextHighlightKey` (a `u64` and a `usize`) and by `usize` (`crates/language_core/src/highlight_cache.rs:20-24,83,130`), whose drops cannot panic. |
| RUSTSEC-2026-0486 (xattr getters mark unwritten bytes initialized for a zero-length buffer) | rustix 1.1.4 | `fs`, `tempfile`, `async-io`, `polling`, `xattr`, `wasmtime`, … | not reachable | The affected functions are `getxattr`, `listxattr` and their variants. Their only caller in the graph is the `xattr` crate, whose only dependent, `async-tar`, calls only `xattr::set` (`async-tar` `src/entry.rs:821`). `rg 'getxattr\|listxattr'` finds no call in rustix's other dependents or in Zed's `fs`. `safe_save` copies extended attributes through `libc`, not rustix. |
| RUSTSEC-2026-0386 (`AsyncFd::new` violates I/O safety) | tokio 1.52.1 | `client`, `gpui_tokio`, `hyper`, `async-tungstenite`, … | not reachable | `rg AsyncFd` finds no use in tokio's direct dependents, in Zed's crates or in `crates/`. |
| RUSTSEC-2026-0395, -0396, -0397, -0399, -0400, -0401, -0402, -0404, -0405, -0406 | zstd-safe 7.3.0 | under `zstd`, as above | not reachable | They concern `CParameter::StableInBuffer`, context cloning, multithreaded contexts, dictionaries, `train_from_buffer`, `Seekable` and out-of-range buffer positions. The graph calls zstd only through `encode_all`, `copy_decode` and `read::Decoder` (RUSTSEC-2026-0391 above), which set none of those parameters and use no dictionary. `seekable` and `zstdmt` are off (`cargo tree -e features`). |

## Unmaintained and yanked

No fix is pending for these; they leave with a Zed bump.

- Unmaintained: RUSTSEC-2025-0052 async-std 1.13.2, RUSTSEC-2026-0543 chrono 0.4.42,
  RUSTSEC-2026-0105 core2 0.4.0, RUSTSEC-2026-0542 humantime 2.3.0, RUSTSEC-2024-0436 paste
  1.0.15, RUSTSEC-2026-0441 pin-utils 0.1.0, RUSTSEC-2025-0134 rustls-pemfile 2.2.0,
  RUSTSEC-2026-0206 rustybuzz 0.20.1, RUSTSEC-2026-0192 ttf-parser 0.25.1, RUSTSEC-2026-0371
  zbus_names 4.3.2, RUSTSEC-2026-0370 zvariant 5.11.0, RUSTSEC-2026-0372 zvariant_derive 5.11.0.
- Yanked: core2 0.4.0, pin-project-lite 0.2.16, spin 0.9.8, spin 0.10.0.

## Record

- Date: 2026-12-07, at `f79b65e8` (`Cargo.lock` updated for `wasmtime 48.0.10`, `1.0.0-beta.2`).
- Tool: `cargo-audit` 0.22.2, `cargo audit --file Cargo.lock --no-fetch`: 0 unignored vulnerabilities and 16 allowed warnings (12 unmaintained, 4 yanked; the 35 vulnerabilities and 22 unsound warnings above are ignored in `.cargo/audit.toml`) among 1,258 locked dependencies.
- Advisory database: `~/.cargo/advisory-db` at `7720381b`, checked offline.
- Rule: a new advisory gets a row here before its id goes into `.cargo/audit.toml`.
- Not covered: the vendored C and C++ (`crates/lexilla/upstream`, `crates/npp_regex/upstream`,
  `crates/uchardet/upstream`) are not crates, and `cargo audit` does not see them.
