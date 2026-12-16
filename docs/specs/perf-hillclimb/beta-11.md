# Beta 11 performance, wire-bytes, layout-stability and suite hillclimb

Beta 11 targets the highest-leverage latency, wire-transfer, layout-shift, concurrency, complexity and CI bottlenecks across Tessera, Agents Notes, `notes_core`, and `AgentNotesIOS`, rebased onto `v1.0.0-beta.10` (`ed19a2b3`) with all security and iOS hardening preserved. Microbenchmarks and app probes below were measured on Apple silicon (`macOS`) or headless Chrome CDP against the pre-overhaul `v1.0.0-beta.9` (`92cddf66`) / `v1.0.0-beta.10` (`ed19a2b3`) baselines as labeled.

## 1. Conditional HTTP ETag cache (`agent_panel`)

`InstallWindow::send` and `agent_panel::install` previously issued unconditional `GET` requests with gzip compression, and `InstallWindow::send` treated `304 Not Modified` as a redirect error (`StatusCode::is_redirection()` includes `304`). Beta 11 persists strong/weak `ETag` and validator headers cleanly via `safe_save`, sends `If-None-Match` when cached bytes remain under the bound limit, and excludes `304 Not Modified` from the redirect branch (verified by `docs/formal/registry-cache/` TLA+ model, 3/3 EXPECT checks).

Measured over 5 live round-trips per mode against `https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`:

| Mode | Request bytes | Response header bytes | Response body bytes | Median total wire bytes | Latency |
| --- | --- | --- | --- | --- | --- |
| Uncompressed `200` | `123` | `1096` | `78,257` | `79,476` | `234.1 ms` |
| Gzip `200` (baseline) | `146` | `1104` | `11,969` | `13,219` | `226.4 ms` |
| Conditional `ETag` `304` (beta 11) | `199` | `1081` | `0` | `1,280` | `211.9 ms` |

Result: **-90.3%** total wire bytes vs gzip baseline (`13,219 B -> 1,280 B`) and **-98.4%** vs uncompressed (`79,476 B -> 1,280 B`).

## 2. Backward plain search SIMD (`npp_core`)

Forward plain search in `crates/npp_core/src/search/plain.rs` already used `memchr` / `memchr2`, while backward search (`Find::run` with `min_pos > max_pos`) stepped backwards character by character via `next_character`. Beta 11 splits `Find::run` into directional helpers and adds `memchr::memrchr` / `memchr::memrchr2` backward slices (`rfind_byte_slices`, `rfind_ascii_ci_slices`, `rscan_ci_candidate`, `rscan_non_ascii_candidate`), verified against a byte-by-byte Scintilla reference model with `proptest!`.

Measured in `--release` on a `9,120,019`-byte document (`cargo test --locked --release -p npp_core --test search_perf -- --ignored --nocapture`, min of 5 iterations):

| Benchmark (`9.12 MB`) | Baseline (`beta.9`) | Candidate (`beta.11`) | Speedup |
| --- | --- | --- | --- |
| `backward_exact_miss_all` | `12,835,583 ns` | `103,208 ns` | **124.4×** |
| `backward_ci_miss_all` | `24,488,042 ns` | `169,834 ns` | **144.2×** |
| `backward_exact_long_scan` | `15,233,084 ns` | `2,703,458 ns` | **5.63×** |
| `backward_ci_long_scan` | `25,981,750 ns` | `3,012,583 ns` | **8.62×** |
| `backward_ci_tail_s_scan` (`U+017F` fold) | `27,867,166 ns` | `5,770,583 ns` | **4.83×** |

Dense marking/result reference (`dense_search`, `20,000` hits): `first=310,458 ns`, `repeat=264,250 ns`, `merge=420,416 ns`, `find=256,000 ns`.

## 3. Single-pass vault scan, heading cursor, highlight table & HTML export

- **`notes_core::Index::build_with_extra` + `agentnotes_ios_core`**: eliminated the duplicate disk read per note in `agentnotes_ios_scan_vault_json` while keeping all `beta.10` `O_NOFOLLOW` / `VaultLock` / `safe_save` boundary protections, replaced `extract_headings`'s $O(H \times N)$ newline rescan with an $O(N)$ incremental newline cursor, and switched `compute_stats` and `extract_snippet` to single-pass scans (`rustup run 1.100.0 cargo test --locked --release -p agentnotes_ios_core bench_scan_200_and_headings_1000 -- --ignored --nocapture`, post-merge `a7e41c4a`):
  - **200-note vault scan**: `29,335,000 ns` (`29.34 ms`) -> `4,386,833 ns` (`4.39 ms`) (**6.69×**)
  - **1,000-heading extraction**: `8,655,583 ns` (`8.66 ms`) -> `116,333 ns` (`0.12 ms`) (**74.4×**)
- **`crates/tessera/src/highlight.rs`**: `Lexed::new` precomputes `[bool; 256]` `keeps` and `[u8; 256]` `paint_group` equivalence tables, eliminating per-run `view.highlight`/`view.style` comparisons in `styled_runs` and `same_paint`.
- **`crates/agentnotes/src/export/html.rs`**: replaced allocating `escape_html` / `escape_attr` / `is_dangerous_url` per-span heap copies with zero-alloc bulk slicing (`push_escaped_html`, `push_slug_id`, `starts_with_ignore_ws_and_case`) and added deduplicated heading `id` attributes matching wikilinks (`bench_export_large_markdown`, `134,060` bytes input):
  - Without heading-ID tracking: `1,314,167 ns` -> `611,875 ns` (**2.15×**)
  - Including deduplicated heading `id` resolution: `1,314,167 ns` -> `823,875 ns` (**1.60×**)

## 4. Layout shift, modern web & iOS state-machine audit

- **HTML export (`agentnotes/src/export/html.rs`)**: audited in real headless Google Chrome via CDP (`Network.setCacheDisabled(true)`, Slow-3G `400 ms` RTT / `50 KB/s` down / `20 KB/s` up) across `(390×844, 1280×840) × (light, dark)` including wikilink clicks, footnote jumps, `Tab` focus, and `<pre>` horizontal scroll:
  - Load `CLS = 0`, total post-interaction `CLS = 0`, `scrollWidth === innerWidth` (`390` and `1280`), `scrollbarGutter: stable`, `0` console errors, `0` external requests.
  - Delayed above-the-fold `/slow.png` loopback control (`390×844`): **reserved `width`/`height`** kept `CLS = 0` (`preTop = 203.77 px` -> `postTop = 203.77 px`), while the **unreserved control** measured `CLS = 0.1237` (`preTop = 66.39 px` -> `postTop = 203.77 px`, `+137.4 px` shift).
- **AgentNotesIOS (`ios/AgentNotesIOS`)**: extracted constant-height `NoteEditorStatusBar` (`ViewThatFits`, `.monospacedDigit()`, `.lineLimit(1)`, reserved indicator width slots, preserving `accessibilityDifferentiateWithoutColor`), added `TLA+` models (`agentnotes-ios-editor`, `agentnotes-ios-library`: 8/8 EXPECT checks), and fixed a `@MainActor` concurrent-save livelock in `NoteEditorModel` (clearing `inFlightSaveTask` inside the task `defer` before waiters resume and unifying `saveIfNeeded`). Verified by `AgentNotesIOSTests` (**16/16**) and `TesseraIOSTests` (**72/72**), 0 Swift warnings.

## 5. Paired Tessera app benchmark (`bench.py`, 5 rounds, base vs cand)

Both binaries (`base` `92cddf66` and overhaul candidate on the shared engine/highlight path) measured `121.78 MB`, `inet_sockets = 0`, and `disk_written_kb = 4 KB` across all 4 scenarios (`empty`, `source`, `large`, `log`):

| Scenario | Metric | Base median (`[min-max]`) | Cand median (`[min-max]`) | Delta |
| --- | --- | --- | --- | --- |
| `empty` | `window_ms` | `300.97 [252.19-316.26]` | `273.15 [266.11-300.05]` | **-9.2%** |
| `empty` | `instructions_to_idle_m` | `2036.9 [2034.55-2284.31]` | `2035.56 [2034.86-2044.13]` | **-0.1%** |
| `source` | `window_ms` | `281.09 [231.52-289.66]` | `255.92 [240.33-286.53]` | **-9.0%** |
| `source` | `idle_ms` | `331.46 [283.21-398.74]` | `315.97 [290.79-338.86]` | **-4.7%** |
| `source` | `idle_cpu_ms_per_s` | `0.67 [0.64-0.7]` | `0.63 [0.57-0.74]` | **-5.6% (clears)** |
| `large` | `cycles_to_idle_m` | `1845.7 [1812.18-1865.71]` | `1808.96 [1769.67-1895.08]` | **-2.0% (clears)** |
| `large` | `instructions_to_idle_m` | `4496.29 [4476.13-4506.62]` | `4495.0 [4478.16-4505.5]` | **-0.0%** |
| `log` | `instructions_to_idle_m` | `4466.6 [4431.46-4468.62]` | `4460.22 [4442.86-4470.95]` | **-0.1%** |

## 6. Test/CI speed, dead code & cognitive complexity

- **Dev test speed (`[profile.dev.package]` `opt-level = 3` empirically filtered)**: optimizing `run_workspace`, `notes_core`, `unicode-normalization`, and `pulldown-cmark` cut warm `run_workspace --test properties` from `7.33 s` (`7.77 s` user CPU) down to `1.86 s–2.23 s` (`1.76 s` user CPU, **3.29×–3.94× faster**) and `notes_core --test properties` from `9.72 s` to `8.53 s`; `flate2`/`imara-diff` were excluded after showing zero gain on `npp_core --test session` (`1.64 s` vs `1.65 s`). Added `CARGO_INCREMENTAL=0` and parallel pre-compilation of `pi_rpc`, `plugin_rpc`, and `lexilla` in `.github/workflows/ci.yml`.
- **Dead code & complexity**: removed `#[allow(dead_code)]` functions (`read_cstr_opt`, `_describe_vault_error`) and `byte_offset_to_line` in `agentnotes_ios_core`; refactored top production complexity hotspots (`Find::run`, `links::mark`, `matched_tags_pos`, `html::render_event`, `integer_compare`), and expanded `agentnotes_ios_core` (`4` proptests) + `npp_core` `bug_ledger_properties` (`17` proptests).
