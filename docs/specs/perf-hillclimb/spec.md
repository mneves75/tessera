# Performance hill-climb

Goal (owner, 2026-11-26): drive down Tessera's latency, bytes and lag, tracking every metric.
Each change keeps Notepad++ behavior, the local-only rule and the save and lifecycle rules of
AGENTS.md.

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
