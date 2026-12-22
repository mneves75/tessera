# Progress

What is being worked on now. Finished releases are in [CHANGELOG.md](CHANGELOG.md), their numbers in
[docs/specs/perf-hillclimb](docs/specs/perf-hillclimb), and older logs in this file's history.

## Beta 12

Plan: [the overhaul spec](docs/specs/overhaul-beta-12/spec.md). Pull request:
[#22](https://github.com/mneves75/tessera/pull/22). Check results: `tests.json`, written by
`./init.sh --json tests.json`.

| Slice | State |
| --- | --- |
| Zed 1.33 and dependencies | Ported; on CI |
| State models | 164 cases match; the AI panel's faults fixed |
| CI | Time limits, no debug info, both apps' tests added |
| Hillclimb | Changes made; measurements pending |
| iOS polish | In progress |
| Prune | A dead copy path, an unused secret scanner and three test-only SHA-256 copies removed |
| Release | Not started |
