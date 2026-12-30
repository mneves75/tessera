# Progress

What is being worked on now. The release is in [CHANGELOG.md](CHANGELOG.md), and measurements are in
[docs/specs/perf-hillclimb](docs/specs/perf-hillclimb).

## 1.0.0-beta.3

TesseraIOS 1.0.0 (10) keeps editor controls stable while saving, searching and replacing.
Build 9 passed 77 simulator tests and launched on an iPhone. Build 10 expands the search counter
to 10,000 matches and puts the full 44-point touch area inside each status button.
The repository tag and App Store distribution have separate version numbers and approval steps.

The menu sweep and the lag check last ran on development build beta 12
([results](docs/specs/perf-hillclimb/beta-12.md)). Since then Tessera's macOS code changed only in how it signs
`shortcuts.xml` and what it does at quit, and Agents Notes for Linux got `zbus` 6.9.0 and the socket limit.
