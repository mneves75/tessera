# 01 — Perf harness: typing and scrolling lag, instruction counts, interleaving

Status: done (2026-11-28)
Type: build
Owner: Opus executor (verified and closed by main session; review: Codex)

## Why

The 0.5.0 round measured launch, idle and memory. It never measured how long a keystroke or a
scroll takes on a big file, which is the lag users feel. Wall-clock medians are also unreliable on
this Mac, whose load average is in the hundreds. A change is kept only when this harness shows it,
so the harness comes first and must be proven sensitive.

## Deliverables

1. **`tools/perf/probe.swift`** also reports, from the same `rusage_info_v4` samples:
   - `instructions_to_idle_m`: `ri_instructions` at idle, in millions.
   - `cycles_to_idle_m`: `ri_cycles` at idle, in millions.
   - `idle_instructions_m_per_s`: instructions over the idle window, in millions per second.

   Existing keys keep their names and meaning.
2. **`tools/perf/bench.py`** takes `--binary NAME=PATH` more than once and interleaves:
   - Each round launches every binary once per scenario, in rotating order, each on its own
     seeded data folder.
   - It prints, per binary and metric, the median, min and max.
   - With two binaries it also prints the median delta in percent and whether B's median falls
     outside A's range ("clears").
   - A single `--binary PATH` keeps working.
   - The new probe keys are summarized like the others.
3. **The in-app lag probe** in `crates/tessera`:
   - It sits behind a new cargo feature `perf-probe`, off by default:
     `perf-probe = ["gpui/profiler"]`. The release build that `build.sh`/`init.sh` produce
     contains none of it. Use `#[cfg(feature = "perf-probe")]` on one module,
     `crates/tessera/src/perf_probe.rs`, plus the minimum hook to start it.
   - It acts only when `TESSERA_PERF_SCRIPT=<path to JSON>` is set. Once the first document
     window has an active editor with its file loaded and Tessera's highlighter has gone idle,
     it runs the script's steps on the main thread:
     - `{"type": "text", "count": N}`: N keystrokes through `Window::dispatch_keystroke`, the
       same `dispatch_event` → input-handler path real typing takes. Characters cycle through
       `text`; `"\n"` uses the `enter` key.
     - `{"scroll": "lines" | "pages", "delta": D, "count": N}`: N `PlatformInput::ScrollWheel`
       events through `Window::dispatch_event`, at the editor's centre. Use pixel deltas so no
       acceleration applies.
     - `{"wait_ms": T}`.
     - `{"goto": "end" | "start" | "middle"}`: move the caret through the editor's own actions
       before typing.
   - Steps are closed loop: the next event is sent only after the previous one's frame has
     been presented. Spawn a foreground task from `on_next_frame` and treat its first poll as
     "frame done"; if that turns out to be wrong, use whatever ordering the code shows, and
     say which.
   - Each step records:
     - `dispatch_us` per event: the synchronous `dispatch_*` call, which contains every
       subscriber's synchronous work. Report p50, p95, p99 and max.
     - `to_frame_us` per event: from just before the dispatch until the frame is done. Report
       p50, p95, p99 and max.
     - GPUI's own `Window::input_latency_snapshot()` and `frame_duration_snapshot()`, taken
       after the step (input-to-present and draw-duration histograms). Report p50, p95, p99,
       max and count. Reset them, or difference them, per step.
     - `instructions_m` and `cpu_ms` for the whole process over the step, from
       `proc_pid_rusage(getpid(), RUSAGE_INFO_V4)` through `libc`, already a dependency.
       Report them per step and per event.
   - The results go as one JSON object to `TESSERA_PERF_OUT`. The process then ends with
     `std::process::exit(0)`: no save, no quit questions. The data folder is a throwaway one.
   - The sensitivity hook, under the same feature: when `TESSERA_PERF_INJECT_US=<n>` is set,
     busy-wait n µs at the start of each `BufferEdited` handling in Tessera's highlighter
     (`crates/tessera/src/highlight.rs`).
4. **`tools/perf/lag.py`**:
   - It builds nothing. It takes `--binary NAME=PATH` (repeatable, perf-probe builds),
     `--runs N` and `--scenario`:
     - `source-type`: 256 KiB C, 200 keys at the middle;
     - `large-type`: 50 MiB C, 200 keys at the middle;
     - `log-type`: 50 MiB `.log`, 200 keys;
     - `large-scroll`: 50 MiB C, 300 line scrolls, then 50 page scrolls.
   - It interleaves the binaries per round, gives each launch a seeded throwaway
     `TESSERA_DATA_DIR`, and kills the process by its PID if it has not exited 180 s after
     launch.
   - It writes per-binary medians and ranges for each recorded number, in the same summary
     shape as `bench.py`.
   - Fixtures: reuse `bench.py`'s `fixture()` by importing it, not by copying.
5. **`init.sh` check `perf-probe-off`**: `strings` of the release binary contains neither
   `TESSERA_PERF_SCRIPT` nor `TESSERA_PERF_INJECT_US`.
6. **Docs.** A "Round 2 harness" section in `docs/specs/perf-hillclimb/spec.md` gives the
   commands, the metric meanings and the A/A noise band you measured.

## Acceptance (the executor shows each)

- `rustup run 1.98.1 cargo build --release -p tessera` with and without `--features perf-probe`,
  and `cargo clippy -p tessera --all-targets --features perf-probe -- -D warnings`, are clean.
  `init.sh` already runs plain clippy.
- **Sensitivity.** `lag.py --scenario source-type` with the same perf binary as `A`
  (`TESSERA_PERF_INJECT_US` unset) and as `B` (`TESSERA_PERF_INJECT_US=3000`, set through a
  `--env NAME=K=V` option) shows:
  - B's `dispatch_us` p50 at least 2.5 ms above A's;
  - `instructions_m` per event higher;
  - GPUI's input-latency p50 higher.
- **A/A noise.** The same binary twice (`A`, `A2`), 5 rounds, `source-type` and `large-type`,
  gives each metric's median spread. Record it in the spec section as the noise band.
- `bench.py` with two `--binary` entries runs 3 interleaved rounds of `empty` and prints the
  new instruction keys.
- `strings` check: the plain release binary has neither variable name; the perf build has both.
- Raw JSON goes under
  `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/notepad++_macos/v060-evidence/harness/`.

## Constraints

- Do not change anything a user sees, and do not change behavior without the feature.
- Touch no file under `vendor/zed/` and no lifecycle, close or rescue path.
- No new crates.
- Build env: see the map's ground rules. Never build into the worktree's `target/`.
