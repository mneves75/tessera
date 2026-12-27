# Beta 8 search performance

Measured on Apple silicon on December 14, 2026. Nine pairs of optimized
executables alternated order, starting with beta 7 at `658bb925`. Both ran
the [same benchmark](../../../crates/npp_core/tests/search_perf.rs) with
case-sensitive literal search, wrapping enabled and bookmarks off. The
candidate was built from the beta 8 search sources at `d11e0723`. Separate
target directories kept the two optimized binaries distinct. Other local
release checks were running, so absolute times may vary.

Each run builds 40 lines of 500 repetitions of `x y ` plus LF. Mark All first
marks x, repeats x without clearing, then adds y to the same layer. Find All
constructs the result block from the original x hits with grouping enabled.
Inputs, match counts, line counts and final mark counts are fixed.

| 20,000 hits | Beta 7 median [range], ms | Beta 8 median [range], ms | Ratio |
| --- | ---: | ---: | ---: |
| First Mark All | 0.311 [0.249–0.402] | 0.287 [0.212–0.315] | 1.1× |
| Repeat Mark All | 718.57 [606.88–806.49] | 0.292 [0.217–0.328] | 2,458× |
| Add second term | 1,067.00 [913.20–1,162.11] | 0.394 [0.348–0.505] | 2,709× |
| Find All result block | 141.33 [108.17–150.72] | 0.282 [0.198–0.323] | 502× |

Ratios use unrounded medians. The smaller control uses ten lines with ten
matches each. Its ratios were 1.1×, 8.5×, 8.8× and 4.8× respectively. The
first-mark ranges overlap. The benchmark excludes disk access, GPUI rendering,
anchor updates and the search itself for the result-block measurement.
These ratios do not describe total application or test-suite speed.

Marking now combines ordered runs once. The equal-layer case skips the merge.
An independent byte mask checks the union after arbitrary batches, including
invalid and touching ranges. The result builder formats one line per group.
Whole UTF-8 characters keep their byte positions after the ASCII prefix.
Truncated characters, partial offsets and multiline hits retain the original
conversion. The timing input is ASCII and fits the 2,044-byte read limit.
It does not measure the cost of that fallback. Generated cases compare both grouping modes with that conversion.

## Reproduce

Use [the pinned toolchain](../../../AGENTS.md) and separate target directories.
Include the identical benchmark file in both revisions. Build each test once
and run the resulting binaries in alternating order with `--ignored --nocapture`.
The four printed durations are nanoseconds. For a single run use

```sh
cargo test --locked --release -p npp_core --test search_perf -- --ignored --nocapture
```
