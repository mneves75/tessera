# Beta 7 idle wakeups

The [beta 6 comparison](beta-6.md) found about two extra wakeups per
second after opening a 50 MiB file. On December 14, 2026, a thread trace
of the beta 6 release build recorded 23 CPU time increases on `blocking-1`
in 11.8 seconds after the initial sample. The first three arrived at 0.458,
0.963 and 1.466 seconds. This trace locates the work. It is separate from
the process-level comparison because frequent sampling can disturb idle time.

In the published `blocking` 1.7.0, a worker checked the queue every 500 ms
and exited only if the pool also exceeded its limit. One worker could stay
alive indefinitely. [The upstream fix](../../spec/16-upstream-tracking.md#beta-7-idle-worker-fix)
lets it exit when the queue is empty and either the timeout has elapsed or
the pool is over its limit. Neither the caret nor the save timer changed.

The [regression test](../../../crates/agent_panel/tests/idle_worker.rs)
places the sole channel sender in worker-local storage. Thread exit destroys
it. The old dependency timed out at 4.01 s. With the patch the receiver
observed disconnection in 0.51 s. The test runs in a dedicated process in
the existing macOS CI job. The time limit allows eight idle intervals.

## Reproduce the comparison

Build `6366f5c2` and the beta 7 revision with the [pinned toolchain](../../../AGENTS.md)
using `cargo build --locked --release -p tessera`. Preserve each binary under
a separate path. Keep the display awake and let other builds finish.

```sh
cargo test --locked -p agent_panel --test idle_worker
python3 -I tools/perf/bench.py --binary base="$BASE" --binary cand="$CAND" --scenario large log --runs 5 --idle 5 --json short.json
python3 -I tools/perf/bench.py --binary cand="$CAND" --binary base="$BASE" --scenario large --runs 3 --idle 20 --json long.json
```

Each binary gets its own seeded data directory. Launch order rotates each
round. Compare medians and ranges, including idle CPU and time to idle.
The [probe](../../../tools/perf/probe.swift) keeps the historical sum and
reports interrupt and package-idle wakeups separately. The sum can include
overlapping events. It does not measure energy consumption or battery life.
See [PR 17](https://github.com/mneves75/tessera/pull/17) for the paired results.
