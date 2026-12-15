# Performance hill-climb

Goal (owner, 2026-11-26): drive down Tessera's latency, bytes and lag, tracking every metric.
Each change keeps Notepad++ behavior, the local-only rule and the save and lifecycle rules of
AGENTS.md.

For the 2026-12-13 comparison, see [beta 6](beta-6.md). It separates network
measurements for user-initiated catalog access from the local startup checks below.

## Metric ledger

`tools/perf/bench.py` measures a release binary. It reports the median and the range of N launches,
each with its own throwaway `TESSERA_DATA_DIR`, which one untimed launch seeds first. "Bytes
transferred" for a local-only app means three things:

- network bytes, which must stay zero (`inet_sockets`, open internet sockets once the app is idle);
- the bytes a user downloads (`binary_mb`, plus the `.app` and archive sizes);
- the disk bytes a launch reads and writes (`disk_read_mb`, `disk_written_kb`).

| Metric | What it is |
| --- | --- |
| `window_ms` | spawn until the first on-screen window of at least 200×200 (CGWindowList) |
| `idle_ms` | spawn until the process uses under 10 ms of CPU in a trailing 500 ms |
| `cpu_to_idle_ms` | user + system CPU spent until idle |
| `idle_cpu_ms_per_s`, `idle_wakeups_per_s` | CPU and wakeups per second over the next 5 s idle |
| `idle_interrupt_wakeups_per_s`, `idle_package_wakeups_per_s` | Interrupt and package-idle counters. The historical total adds them and may count overlapping events. |
| `footprint_mb`, `peak_footprint_mb` | physical footprint at the end, and its lifetime peak |

Scenarios:

- `empty`: no file.
- `source`: a 256 KiB C file.
- `large`: a 50 MiB C file. This is under Notepad++'s 200 MiB large-file threshold, so it is
  styled.
- `log`: the same 50 MiB as `.log`, with no lexer and no grammar.

Method: copy the binary to the internal disk, keep the machine quiet (no build or test running),
and use at least 10 runs (5 for the 50 MiB scenarios). A change is kept only when its median beats
the baseline's range.

## Baseline (a83411f2, pass A, 2026-11-26)

| Scenario | window ms | idle ms | CPU to idle ms | idle CPU ms/s | wakeups/s | footprint MB | peak MB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| empty | 5771 (3301-7296) | 6580 | 1341 | 3.95 | 4.7 | 97.6 | 188.1 |
| source | 4726 (2579-9832) | 5756 | 1448 | 3.95 | 4.6 | 114.2 | 205.7 |
| large | 5523 | 32795 (21329-46684) | 16925 | 0.66 | 2.4 | 2339.3 | 2429.6 |
| log | 5503 | 13823 | 4697 | 0.87 | 2.8 | 525.0 | 615.7 |

The binary is 167.3 MiB. No scenario opened an internet socket. Disk writes were 4 KiB per launch.

Pass A ran on a busy machine: its empty launches climbed from 3.3 s to 7.3 s across the series.
Comparisons below are interleaved instead (`interleave`: one launch of each binary per round, 10
rounds, each binary on its own seeded data folder), so drift hits every binary alike.

## Findings

1. **Launch blocks on the font catalog.** `themes::apply` resolves Default Style's `fontName`
   through `resolve_font`, which built the whole CoreText face catalog first. That is 1,263 faces
   on the measuring Mac, each with five synchronous XPC calls to the font daemon: about 2.0 s of
   wall time on the main thread before the first window, though the default font ("Lilex") is a
   family and never needs the catalog. `sample` put about 63 % of `did_finish_launching` there.
2. **Zed's tree-sitter parse dominates large files.** About 17 s of CPU and 2.3 GB of footprint for
   the 50 MiB C file come from the C grammar parsing the whole buffer (`ts_parser_parse`,
   `ts_subtree_*`). The baseline kept Zed's grammars for
   "brackets, indentation and outline" (ADR 0017). In that build:
   - Zed's bracket highlight is patched off, and Tessera's auto-insert replaces Zed's autoclose.
   - Zed folds by indentation, not by syntax (`display_map.rs` `crease_for_buffer_row`).
   - The Function List is Notepad++'s own.
   - Only `MaintainIndent="2"` (advanced) reaches the grammars, through Zed's `SyntaxAware`
     auto-indent, and only for the 12 languages that have a grammar. The default is `1`.
3. **After P1, launch still lists every font family through Zed's `FontFamilyCache`.** GPUI's
   `all_font_names` reads the family of each of the 1,263 face descriptors and sorts them
   (`CompareLocalizedDescriptorsByTraitsAndPrecedence`): about 0.9 s of `themes::apply` in an
   Instruments Time Profiler trace. `CTFontManagerCopyAvailableFontFamilyNames` returns the same
   266 families in 25-60 ms.
4. **The binary carries about 43 MiB of symbol table** (`__LINKEDIT`); `__TEXT` is 127.7 MiB.

## Changes

| # | Change | Status |
| --- | --- | --- |
| P1 | `npp_core::theme::resolve_font` takes the catalog lazily; a family match never builds it | kept |
| P1b | `themes::installed_families`: CoreText's family list plus Zed's embedded fonts, once per process, for every Tessera family lookup | kept |
| P2 | Zed's grammars out (`languages` without `load-grammars`); Notepad++'s `maintainIndentation` ported natively (EDIT-INDENT-1, `docs/spec/03-editing.md`) | kept |
| P3 | Release binary stripped (`strip = "symbols"`), symbols kept in a packed dSYM beside it in the build folder | kept |
| P4 | Smart highlighting returns before building the whole-document search engine when the main selection is empty | kept |

Interleaved, 10 rounds, median [min-max]:

| Scenario | Metric | a83411f2 | P1 | P1b |
| --- | --- | --- | --- | --- |
| empty | window ms | 1720 (1280-3403) | 1056 (933-2098) | 643 (421-1662) |
| empty | CPU to idle ms | 832 (684-975) | 546 (497-660) | 329 (270-397) |
| empty | peak footprint MB | 159.8 | 154.9 | 149.9 |
| source | window ms | 1930 (1102-3429) | 1159 (828-1626) | 598 (382-804) |
| source | CPU to idle ms | 981 (710-1147) | 709 (587-791) | 460 (382-545) |
| source | peak footprint MB | 177.0 | 171.8 | 166.2 |

Idle CPU (1.1 ms/s) and wakeups (3-3.5/s) did not move.

P2 and P3 measured together (grammars off, stripped) against P1b, interleaved, median [min-max]:

| Scenario | Metric | P1b | P2+P3 |
| --- | --- | --- | --- |
| large (50 MiB C) | CPU to idle ms | 8759 (8715-8825) | 835 (811-870) |
| large | idle ms | 8694 | 719 |
| large | peak footprint MB | 2443 | 576 |
| source | CPU to idle ms | 406 (357-508) | 323 (304-375) |
| source | peak footprint MB | 166.5 | 153.6 |
| source | window ms | 493 (374-584) | 505 (427-673), unchanged |

3 rounds for large, 5 for source. The binary is 167.2 MiB at P1b, 128.2 MiB stripped, 117.2 MiB
stripped without grammars (gzip 55.4, 49.7 and 48.4 MiB). In this measurement, disabling grammars
reduced the stripped binary by 11.0 MiB (8.6%). The dSYM's UUID matches the binary and `atos`
symbolicates through it.

The P2 release build with native indentation is 122,879,248 bytes (117.19 MiB), up 33,136 bytes
from the existing grammars-off build in the same target directory.

P2 (native indentation, smart-highlight guard) against P2+P3, interleaved, 5 rounds, median
[min-max]. The machine was at load average 47 from other work, so the absolute figures are about
five times the quiet figures above; both binaries saw the same load:

| Scenario | Metric | P2+P3 | P2 |
| --- | --- | --- | --- |
| large (50 MiB C) | CPU to idle ms | 4087 (4029-4244) | 4027 (3954-4206) |
| large | peak footprint MB | 617.6 | 609.5 |
| large | footprint MB | 530.3 | 518.9 |
| large.java (50 MiB) | CPU to idle ms | 4158 (4011-7046) | 4050 (3933-4300) |
| large.java | peak footprint MB | 609.2 | 608.2 |
| source | CPU to idle ms | 578.5 (508-797) | 577.0 (533-772) |
| source | peak footprint MB | 184.4 | 186.2 |

P2 is neutral within noise: the native indentation runs only on Enter and typed braces, and the
guard saves about 10 MB of the 50 MiB file's steady footprint.

## Conclusions on the remaining leads

- **Large-file memory (about 520 MB for 50 MiB).** About 290 MB is live heap. Lexilla's document
  (`highlight.rs` `Lexed::new`) holds the text and one style byte per character, plus line starts:
  about 116 MB, which is Scintilla's own layout in Notepad++. Zed's rope holds the buffer once
  more. The rest is freed blocks the system allocator retains. Kept: sharing one text store
  between Zed and Lexilla means a C++ document over Zed's rope, a large change for one scenario.
- **Idle cost (about 1.1 ms/s, 3 wakeups/s).** The wakeups are the caret blink redrawing the
  window. The blink is Notepad++'s (`Caret blinkRate`, `preferences.rs`), so it stays.
- **Not measured:** typing and scrolling latency on a large file.

## Round 2 harness

The 0.6.0 round measures the lag a user feels while typing and scrolling. It also counts retired
instructions, which hold steadier than wall time on a machine at a load average in the hundreds
(`docs/specs/release-0.6.0/issues/01-perf-harness.md`). The baseline is the installed 0.5.0 app,
whose code is 572deb31's. Its provenance is in
`<external-scratch>/v060-evidence/BASELINE.md`. It has no lag
probe, so it serves `bench.py` only. `lag.py` needs a perf build of each side.

### Commands

```bash
# A perf build has the lag probe compiled in. init.sh and build.sh never make one.
rustup run 1.98.1 cargo build --locked --release -p tessera --features perf-probe
cp "$CARGO_TARGET_DIR/release/tessera" "$EVID/tessera-perf-$(git rev-parse --short HEAD)"

# Typing and scrolling lag. Binaries alternate in every round.
python3 -I tools/perf/lag.py --binary base=<perf build> --binary cand=<perf build> --runs 5 \
  --scenario source-type large-type log-type large-scroll --json <out.json>

# Sensitivity: one binary, with a known 3 ms added to every edit in B.
python3 -I tools/perf/lag.py --binary A=<perf build> --binary B=<perf build> \
  --env B=TESSERA_PERF_INJECT_US=3000 --runs 5 --scenario source-type --json <out.json>

# Launch, idle and memory, now with instruction counts and interleaved binaries.
python3 -I tools/perf/bench.py --binary base=<release> --binary cand=<release> --runs 5 \
  --scenario empty source large log --json <out.json>
```

`bench.py` and `lag.py` take `--binary NAME=PATH` more than once, or one bare path. Each round
launches every binary once per scenario, starting from a different binary each round. Every binary
gets its own seeded throwaway `TESSERA_DATA_DIR`, and `lag.py` copies it fresh for each launch.

The reports print each metric's median and [min-max] for every binary. For every binary after
the first, they also print the median's delta in percent and whether it "clears", meaning it falls
outside the first binary's [min-max]. Clearing is not enough to keep a change. In A/A runs of one
binary, some metrics cleared at 3 rounds, and the footprint cleared at 5 rounds on a 0.4% delta.
A change is kept only when its median also moves by more than that metric's A/A band (below).

`init.sh` runs two checks for the harness:

- `perf-probe-off` fails when `strings` of the release binary finds `TESSERA_PERF_SCRIPT` or
  `TESSERA_PERF_INJECT_US`.
- `perf-tools` runs `tools/perf/perf_test.py`, which stubs every launch.

### The lag probe

The probe lives in `crates/tessera/src/perf_probe.rs`, behind the `perf-probe` feature
(`gpui/profiler`). It acts only when `TESSERA_PERF_SCRIPT` names a JSON script
`{"steps": [...]}`. It writes one JSON object to `TESSERA_PERF_OUT`, then ends the process with
`std::process::exit`: no save and no questions. The exit status is 1 when it recorded `{"error"}`.

The probe waits until three things hold:

- the first window's active item is an editor showing its loaded file;
- that editor has been laid out;
- `highlight::settled` holds: the highlighter painted to the end of the window and has no paint
  waiting.

It gives up after 150 s. It then focuses the editor, runs one warm-up frame and plays the steps.
Every step is closed loop: the probe sends the next event only after the frame showing the
previous one has been presented.

"Presented" follows the code's own order. A `Window::on_next_frame` callback runs at the start of
the next frame handler (`gpui/src/window.rs:2008-2022`), before that handler draws and presents
(`window.rs:2042-2043`). The task the callback spawns first polls after the handler returns. So a
step's `to_frame_us` ends once the frame was drawn and handed to Metal, not when the display
scanned it out.

| Step | What it does |
| --- | --- |
| `{"type": "text", "text": T, "count": N}` | N keystrokes through `Window::dispatch_keystroke`, cycling through T; `"\n"` is the `enter` key |
| `{"scroll": "lines" \| "pages", "delta": D, "count": N}` | N `PlatformInput::Scroll` events (GPUI's name for the wheel event) through `Window::dispatch_event` at the editor's centre, each D lines or D pages in pixels, so no acceleration applies; a page is the visible whole lines |
| `{"wait_ms": T}` | waits T ms |
| `{"goto": "start" \| "middle" \| "end"}` | `editor::MoveToBeginning`, `editor::MoveToEnd`, or the caret at the start of the middle row through `change_selections` with a centred autoscroll |

`lag.py`'s scenarios type `int k = 0;\n` over and over. The text has no bracket or quote to
auto-close and no `(` to open a call tip, and it includes Enter:

| Scenario | File | Steps |
| --- | --- | --- |
| `source-type` | 256 KiB C | goto middle, 200 keys |
| `large-type` | 50 MiB C | goto middle, 200 keys |
| `log-type` | 50 MiB `.log` | goto end (a log grows at its end), 200 keys |
| `large-scroll` | 50 MiB C | 300 line scrolls of one line, then 50 page scrolls of one page |

The sensitivity hook is part of the perf build. With `TESSERA_PERF_INJECT_US=<n>` set, the
highlighter busy-waits n µs at the start of each `BufferEdited` handling (`highlight.rs`).

### Metrics

`lag.py` names each metric `<step>.<metric>[.<stat>]`, for example
`text.dispatch_us.p50`. The step is `text`, `scroll-lines` or `scroll-pages`.

| Metric | What it is |
| --- | --- |
| `dispatch_us` p50/p95/p99/max | each event's synchronous dispatch, up to the end of the update that sent it, so every subscriber's synchronous work counts, the highlighter's included |
| `to_frame_us` p50/p95/p99/max | each event, from just before its dispatch until its frame was presented (above) |
| `gpui_input_latency_us` p50/p95/p99/max/count | GPUI's input-to-present histogram, differenced over the step |
| `gpui_draw_us` | GPUI's draw-duration histogram over the step |
| `gpui_dirty_to_present_us` | GPUI's histogram from the window turning dirty to present, over the step |
| `instructions_m`, `cpu_ms` | the whole process over the step (`proc_pid_rusage`, `RUSAGE_INFO_V4`); `instructions_m_per_event` and `cpu_ms_per_event` divide them by the events sent |
| `wall_ms` | the step, start to end |
| `buffer_len` | the buffer's length in bytes after the step |
| `ready_ms`, `window_active` | per launch: from process start until the probe began, and 1 when the window was key, since GPUI throttles an inactive window's frames |

GPUI's input-latency histogram counts an event only when its own `dispatch_event` invalidated the
window (`profiler.rs:1272-1300`). It measures from that dispatch's start to the end of the next
present (`profiler.rs:1480-1500`). A typed character reaches the editor through the input handler
after `dispatch_event` has returned (`window.rs:5823-5845`), so that histogram leaves it out. Enter
is an action, so the histogram counts it, and so it counts the scrolls.

`bench.py` and `probe.swift` add three numbers. Their source is the same `rusage_info_v4` samples:

| Metric | What it is |
| --- | --- |
| `instructions_to_idle_m`, `cycles_to_idle_m` | retired instructions and cycles until idle, in millions |
| `idle_instructions_m_per_s` | instructions per second over the idle window, in millions |

### Sensitivity and A/A noise band (0bb544ec / 572deb31, 2026-11-28)

Sensitivity (`lag-sensitivity-3000us.json`, 3 interleaved rounds, `source-type`, `B` with `TESSERA_PERF_INJECT_US=3000`):

- `text.dispatch_us.p50`: A `2443.9 µs` `[2214.0–2471.1]` vs B `5350.0 µs` `[5190.5–5499.8]` (**+2906 µs**, +118.9%, clears).
- `text.instructions_m_per_event`: A `60.66 M` `[60.2–62.7]` vs B `72.94 M` `[72.7–73.2]` (+20.2%, clears).
- `text.gpui_input_latency_us.p50`: A `32571 µs` vs B `32850 µs` (+0.9%, higher; `window_active=0` throttles inactive windows to 30 Hz vsync ≈ 33.3 ms).

A/A noise band (`lag-aa-5-base.json` and `bench-aa-5-installed.json`, 5 interleaved rounds of the same binary):

| Scenario | Metric | A median [min–max] | A2 median | A/A spread |
| --- | --- | --- | --- | --- |
| `empty` (`bench.py`) | `instructions_to_idle_m` | 2673.3 [2652.2–2734.7] | 2671.2 | 0.1 % |
| `empty` (`bench.py`) | `window_ms` | 3277.5 [1669.6–5433.7] | 3112.0 | 5.1 % |
| `empty` (`bench.py`) | `footprint_mb` | 81.3 [81.0–88.8] | 81.0 | 0.4 % |
| `source` (`bench.py`) | `instructions_to_idle_m` | 3187.4 [3144.8–3232.3] | 3220.8 | 1.0 % |
| `source` (`bench.py`) | `window_ms` | 3206.7 [2385.2–4116.4] | 2490.2 | 22.3 % |
| `source-type` | `text.instructions_m_per_event` | 63.92 [59.9–71.6] | 62.52 | 2.2 % |
| `source-type` | `text.dispatch_us.p50` | 2801.5 [2244.9–5214.0] | 2540.6 | 9.3 % |
| `large-type` | `text.instructions_m_per_event` | 1702.36 [1624.1–1732.4] | 1702.34 | 0.0 % |
| `large-type` | `text.dispatch_us.p50` | 5777.0 [5226.0–7115.7] | 6784.1 | 17.4 % |
| `large-type` | `text.cpu_ms_per_event` | 138.64 [129.9–139.7] | 136.67 | 1.4 % |
| `log-type` | `text.instructions_m_per_event` | 1528.74 [1484.9–1581.3] | 1529.61 | 0.1 % |
| `log-type` | `text.dispatch_us.p50` | 2641.6 [2611.4–2747.9] | 2994.5 | 13.4 % |
| `large-scroll` | `scroll-lines.instructions_m_per_event` | 159.81 [156.2–163.6] | 159.81 | 0.0 % |
| `large-scroll` | `scroll-lines.dispatch_us.p50` | 1071.4 [1039.2–1097.6] | 1073.4 | 0.2 % |
| `large-scroll` | `scroll-lines.to_frame_us.p95` | 46112.6 [36344.9–97317.8] | 44232.9 | 4.1 % |
| `large-scroll` | `scroll-pages.instructions_m_per_event` | 38.84 [38.5–39.7] | 38.66 | 0.5 % |
| `large-scroll` | `scroll-pages.dispatch_us.p50` | 1146.1 [1093.7–1429.8] | 1195.6 | 4.3 % |

Instruction counts (`instructions_m_per_event`, `instructions_to_idle_m`) stay within 0.0–2.2 % even while concurrent builds run on the machine, whereas wall-clock medians vary up to 17–22 %. A change is kept only when its primary instruction/CPU or dispatch median clears both the baseline range and the A/A band above.

Raw JSON: `<external-scratch>/v060-evidence/harness/` (`bench-empty-3-installed-aa.json`, `bench-aa-5-installed.json`, `lag-sensitivity-3000us.json`, `lag-aa-5-base.json`).

## Round 2 results (0.6.0)

Measured as retired instructions in the headless bench; the rows and their commits are in
`docs/specs/release-0.6.0/issues/02-hillclimb.md`.

- A mid-document edit and restyle of a 50 MiB C file: 11.17 M → 0.60 M instructions (−94.6 %).
- One word-completion call: 2777 M → 271 M instructions (−90.2 %), same results.
- Brace matching no longer moves the gap to the end of the document on every keystroke.
- C2–C4 were not attempted; C5 (styling without a full Lexilla mirror) is deferred as a design
  change.
