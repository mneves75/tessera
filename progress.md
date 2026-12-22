# Progress

What is being worked on now. Finished releases are in [CHANGELOG.md](CHANGELOG.md), their numbers in
[docs/specs/perf-hillclimb](docs/specs/perf-hillclimb), and older logs in this file's history.

## Beta 12

Released as `v1.0.0-beta.12`. Plan: [the overhaul spec](docs/specs/overhaul-beta-12/spec.md). Check
results: [pull request #22](https://github.com/mneves75/tessera/pull/22).

| Slice | State |
| --- | --- |
| Zed 1.33 and dependencies | Done. 55 of 57 accepted advisories resolved |
| State models | Done. 164 cases match, and the AI panel's faults are fixed |
| CI | Done. Time limits, and both apps' own tests |
| Hillclimb | Done. [Measurements](docs/specs/perf-hillclimb/beta-12.md) |
| iOS polish | Done. Both simulator suites pass |
| Prune | Done. A dead copy path, an unused secret scanner and three test-only SHA-256 copies removed |

Still to do, with the display unlocked: run the menu sweep (`tools/sweep/`) and the typing-lag probe
(`tools/perf/lag.py`) on beta 12.
