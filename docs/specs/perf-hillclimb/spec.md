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
   `ts_subtree_*`). ADR 0017 keeps Zed's grammars for "brackets, indentation and outline", but in
   practice:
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
