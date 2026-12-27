# Progress

What is being worked on now. Finished releases are in [CHANGELOG.md](CHANGELOG.md), their numbers in
[docs/specs/perf-hillclimb](docs/specs/perf-hillclimb), and older logs in this file's history.

## Beta 13

| Slice | State |
| --- | --- |
| Beta 12's menu sweep and lag check | Done. No command failed ([results](docs/specs/perf-hillclimb/beta-12.md)) |
| Sweep tool | Done. Works with `cua-driver` 0.78, and on a Mac that is not in English |
| Unsigned `shortcuts.xml` | Done. If a changed file cannot be signed, a save and Validate say why |

Not run on beta 13: the menu sweep and the lag check. Tessera's only code change is how it signs
`shortcuts.xml`; Agents Notes for Linux gets `zbus` 6.9.0.
