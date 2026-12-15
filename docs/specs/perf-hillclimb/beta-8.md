# Beta 8 search performance

Measured on Apple silicon on December 14, 2026. Nine pairs of optimized
executables alternated order, starting with beta 7 at `c57f88c8`. Both ran
the [same benchmark](../../../crates/npp_core/tests/search_perf.rs) with
case-sensitive literal search, wrapping enabled and bookmarks off. The
candidate contained the two search changes before the version bump.

Each run builds 40 lines of 500 repetitions of `x y ` plus LF. Mark All first
marks x, repeats x without clearing, then adds y to the same layer. Find All
constructs the result block from the original x hits with grouping enabled.
Inputs, match counts, line counts and final mark counts are fixed.

| 20,000 hits | Beta 7 median [range], ms | Beta 8 median [range], ms | Ratio |
| --- | ---: | ---: | ---: |
| First Mark All | 0.256 [0.245–0.313] | 0.219 [0.211–0.269] | 1.2× |
| Repeat Mark All | 632.96 [609.56–681.94] | 0.222 [0.214–0.265] | 2,858× |
| Add second term | 904.64 [891.98–969.25] | 0.351 [0.339–0.406] | 2,580× |
| Find All result block | 110.17 [105.73–119.91] | 0.230 [0.206–0.284] | 480× |

Ratios use unrounded medians. The smaller control uses ten lines with ten
matches each. Its ratios were 1.0×, 8.2×, 7.7× and 5.4× respectively. The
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

The original run copied each executable out of one target directory before
rebuilding. For easier attribution, use [the pinned toolchain](../../../AGENTS.md) and separate target directories.
Include the identical benchmark file in both revisions. Build each test once
and run the resulting binaries in alternating order with `--ignored --nocapture`.
The four printed durations are nanoseconds. For a single run use

```sh
cargo test --locked --release -p npp_core --test search_perf -- --ignored --nocapture
```
