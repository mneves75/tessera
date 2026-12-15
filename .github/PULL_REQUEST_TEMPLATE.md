## Summary

<!-- Describe what changed and why. Link relevant spec chapters or ADRs. -->

## Verification

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --locked --workspace --all-targets -- -D warnings`
- [ ] Relevant tests pass (include a test that fails without the fix for bug/security changes)
- [ ] `python3 -I tools/vendor_zed.py --check` (if any `vendor/zed` patch or `Cargo.toml` Zed pin changed)
- [ ] Updated `docs/spec/portability-ledger.csv` (if any vendored or ported file changed)
- [ ] Confirmed no secrets, private paths, or real user notes are included
