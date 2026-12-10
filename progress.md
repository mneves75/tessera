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
- [x] Phase 13: Final iOS lifecycle & resource-budget fixes (`loadGeneration` reload sync + `WeakDocumentRef`, `isClosing` close guard, `TesseraTextView` `UITextViewDelegate` exact UTF-16 range & CRLF normalization, `read_bound_at_most` 16 MiB cap, `Searcher::replace_up_to` 32 MiB/10k budget, serialized external URL open queue, `ReplaceApplyStatus`); verified via `./init.sh --app --formal --advisories` (`24/24` pass, `106/106` formal, `tessera.dSYM FCF0F64D-5790-302C-90EB-1EE9522181BB`), `./build.sh` (`0BBDC7DB-0656-3165-87E4-C3039A568A88`), `crates/agentnotes/bundle.sh`, `./ios/build_ios.sh` (`21/21` XCTests, `0` Swift warnings), `cargo test -p npp_core -p tessera_ios_core` (`14/14` + all `npp_core` suites), and macOS smoke launches (`ALL_BUNDLES_SMOKE_OK`)
