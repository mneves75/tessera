# Progress

What is being worked on now. The release is in [CHANGELOG.md](CHANGELOG.md), and measurements are in
[docs/specs/perf-hillclimb](docs/specs/perf-hillclimb).

## 1.0.0-beta.3

TesseraIOS 1.0.0 (11) keeps editor controls stable while saving, searching and replacing.
Build 10 passed 76 tests on the iOS 27.3 simulator. With Reduce Motion on, the navigation buttons
stayed in place at zero, two and over 10,000 matches. Both status buttons measured 44 points high.
The signed build installed on an iPhone. The device was locked at launch, so the last confirmed
launch on hardware is still build 9.
Build 11 changes the bundle ID to `com.mvneves.tessera`, which App Store Connect accepts, and adds
the privacy manifest, the supported orientations and the export-compliance answer. Its Swift and Rust
code is build 10's. It passed the same 76 tests, installed on the iPhone and is on TestFlight.
Taking the App Store screenshots showed a blank Undo and Redo button and a cut-off status bar on
iPhone, both there since beta 1, and a status bar that kept the old cursor position after Find.
Build 12 fixes all three. Testing it on an iPhone exposed a permissions failure when creating
or saving a document. Build 13 checks whether the temporary file or folder already has no
extended ACL when the iOS sandbox refuses to clear it. The writer still stops on an existing
ACL or an inconclusive check.
The repository tag and App Store distribution have separate version numbers and approval steps.

The menu sweep and the lag check last ran on development build beta 12
([results](docs/specs/perf-hillclimb/beta-12.md)). Since then Tessera's macOS code changed only in how it signs
`shortcuts.xml` and what it does at quit, and Agents Notes for Linux got `zbus` 6.9.0 and the socket limit.
