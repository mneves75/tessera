# Tessera `1.0.0-beta.5` Progress

Branch: `feat/v1-0-0-beta-5`
Baseline commit: `10b9ee5d` (`v1.0.0-beta.4`, Zed `v1.31.0`, Rust `1.100.0`)

## Checklist
- [x] Phase 0: Origin sync & worktree `../tessera-wt-beta5` created
- [x] Phase 0b: Baseline binary, `cccc`, and LOC snapshot captured (`/tmp/tessera-bench-base/tessera`, `cccc` sum `19,450`)
- [x] Phase 1: Zed `v1.32.0` upgrade, `gpui` audit + `gpui#291` backport, Notepad++ `v8.9.9.1` & Nextpad++ `v1.1.4` parity (`1b174836`, `2d4aecfe`, `feat(parity)` commit)
- [x] Phase 2: Empirical Hillclimb performance loop (`.scratch/hillclimb/decision.tsv`, 7 iters: 4 kept `ee0c427e`/`22d76996`/`9b3ad636`/`1fee5c65`, 3 reverted; `url::find` `4964->27.9us`, `xml_tags` `13804->4970us`, `classify_kind` `230->175us`; `bench-final.json` `idle_instructions_m_per_s` `-10.1%`..`-13.0% clears`; `lag.py` skipped — `CGSSessionScreenIsLocked=Yes`)
- [x] Phase 3: Formal verification (`everystate 0.4.1`, **106/106** checks: `install-proxy`, `find-session`, `preview-sync`, `docs/formal/FINDINGS-v12.md`)
- [x] Phase 4: 28-point defensive security audit & fixes (`docs/security/audit-28-checklist.md`, `install.rs` `is_global_ip`/userinfo/`443` enforcement, `link.rs` + `parse.rs` tests)
- [x] Phase 5: Complexity (`cccc`) refactoring (`21045 -> 20837`, 6 top functions split), `proptest` on `is_global_ip` (`0.0.0.0/8` fixed) + `url::find`, `mneves-prune-tests` audit (`0` redundant tests removed)
- [x] Phase 6: Sped up `init.sh --app` (removed duplicate thin-LTO `tessera` compile, `INIT_OTHER_JOBS=4`), updated `tests/scripts_test.py` (15/15), and split `.github/workflows/ci.yml` (`formal-and-apple` concurrent with `vendor-and-formal`)
- [x] Phase 7: Native SwiftUI Liquid Glass iOS/iPadOS version (`crates/tessera_ios_core` C ABI + `ios/TesseraIOS` `DocumentGroup`/`DocumentGroupLaunchScene` + `ios/build_ios.sh`, `TesseraIOSTests` 3/3 passed, `iPhone 18 Pro` & `iPad Pro 13-inch (M5)` screenshots verified)
- [x] Phase 8: Bump `1.0.0-beta.5`, docs, `./init.sh --app --formal --advisories` (24/24 checks pass), `bundle.sh`, `ios/build_ios.sh`, smoke launches
- [x] Phase 9: First independent review remediation (`H1`, `M1`–`M5`, `L1`–`L8`) committed at `18079b96`
- [x] Phase 10: Second independent review fixes committed at `073ca75f`
- [x] Phase 11: Third-pass fixes committed at `49feb5e0`
- [x] Phase 12: Fourth-pass fixes committed at `4da78568`
- [x] Phase 13: Fifth-pass fixes committed at `86fb8e5b`
- [x] Phase 14: Sixth-pass fixes committed at `fefa15f5`
- [x] Phase 15: Final hardening (`BoundedBackInserter` mid-expansion Boost regex byte cap in `BoostRegExSearch.cxx` + `SHA256SUMS` + `portability-ledger.csv`, RFC 8215 `64:ff9b:1::/48` block in `agent_panel`, 16 MiB encoded save-size cap on Replace All/transforms + streaming non-sort transforms & `MAX_IOS_SORT_LINES` cap in `tessera_ios_core`, `applyUtf16Edit(..., expectedLoadGeneration:)`, `textStorage.replaceCharacters` Undo/Redo for normalized paste, off-main-actor `LineToolsSheet`, bytewise sort check, `.task(id: model.revision)`); verified via `cargo test` (`npp_regex`, `npp_core` 464+, `agent_panel`, `tessera_cli` 36/36, `tessera_ios_core` 17/17), `./ios/build_ios.sh` (`28/28` XCTests, `0` Swift warnings), `./init.sh --app --formal --advisories` (`23/24` pass in parallel + standalone `tools/vendor_zed_test.py` 12/12 `OK`, `0D6EE6F7-16EE-3D14-941D-64894ABA6896`), `crates/agentnotes/bundle.sh`, `./build.sh` (`9153BF12-944D-3DCB-A5CF-67A8FFB749EA`), and macOS smoke launches (`ALL_BUNDLES_SMOKE_OK`)
- [x] Phase 16: Final review (`P2`/`P3`) remediation (`process_range_limited` stall-before-limit cap check in `npp_core`, `reconcile_range_edit` `widen_before`/`widen_after` CR+LF break coalescing + `remove_empty` ASCII space/tab parity in `tessera_ios_core`, `TesseraSceneRootView` per-scene `@State incomingURL`, `unicodeScalars` range validation, unified `registerSnapshotTransition` Undo/Redo with `priorExceptions` on ordinary mixed-EOL edits, `project.yml` SDK-scoped library search paths + `./ios/build_ios.sh --all`); verified via `cargo fmt --all --check`, `cargo clippy --locked` (host + `aarch64-apple-ios-sim` + `aarch64-apple-ios` `-D warnings`), `./ios/build_ios.sh --all` (**31/31** simulator XCTests `** TEST SUCCEEDED **`, 0 Swift warnings + `iphoneos` device `** BUILD SUCCEEDED **`), `./init.sh --app --formal --advisories --json tests.json` (23/24 pass incl. `test`, `sanitizers`, `save-orderings`, `formal` 106/106, `clippy`, `app` `169B5BC7-EEEB-3D81-938E-70E15D17BE37`, `advisories` + standalone `python3 -I tools/vendor_zed_test.py` 12/12 `OK`), `tessera_cli` 36/36, `./crates/agentnotes/bundle.sh`, `./build.sh` (`C274521C-3F29-3019-B55E-00C14D45C06D`), and isolated macOS smoke launches (`ALL_BUNDLES_SMOKE_OK`)
