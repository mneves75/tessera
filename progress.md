# Progress — Tessera 0.2.0

Branch `spec/v8.9.9`. Check results: `tests.json`, written by `./init.sh`. Evidence per commit:
`docs/verification/2026-11-11-ui-m4a-fixes.md`. Security gate records:
`.scratch/security-gate/` (git-ignored, release evidence).

## Done

- [x] UI chrome redesign (tab bar, window, status bar, menus), accepted on offscreen images and live
- [x] M4a: syntax colours for every built-in Notepad++ language, light and dark (ADR 0009)
- [x] Audit fixes X1–X7, cleanup C1–C3
- [x] First independent verification (FAIL), correction, second verification (FAIL on A9 only;
      owner accepted the literal miss)
- [x] Security gate on `0f3518c`: BLOCK; hardening pass specified (`docs/specs/hardening/spec.md`)
- [x] K1 save binding, K2 temporary-file ACL, K4 hardened runtime + ADR 0010, K3 disproved live
- [x] T1 stale window title after a launch with files; T2 binding gaps
- [x] K5 fuzzing (`tools/fuzz.sh`), K6 advisory query (`tools/check-advisories.sh`)
- [x] K7 race-proof save writer (`18bb78d`); K7.1 correction after its review (`9feefe4`)
- [x] `init.sh`, `tests.json`, `progress.md`

## In progress

- [ ] Codex adversarial review of K7 + K7.1. This is K7's last fix: a new break stops the work
      and goes to the owner.

## Next

- [ ] Reinstall (`./init.sh --app`) and live-check a save
- [ ] Freeze the candidate (tree hash); fresh `mneves-verify` (Codex, screen unlocked)
- [ ] New full `mneves-security` deploy gate with independent acceptance
- [ ] On a verify PASS and a gate PASS or WAIVED: create `main`, delete `spec/v8.9.9`, tag `v0.2.0`,
      build signed with the Developer ID identity, install
- [ ] Leftovers gate; remove superseded handoffs and `.scratch/fuzz-reproducers` once cited

## Blocked on the owner

- Git remote URL (push)
- `SECURITY.md` contact (SEC-20), secrets statement (SEC-12), incident runbook (SEC-21),
  notarization credential, or a named waiver (owner, reason, expiry) for each

## Later milestones

- M2b app integration and its six recorded core defects; M3a search (Boost.Regex advisory
  OSV-2024-914 becomes relevant there); upstream reports for the six vendored sanitizer findings
  (needs the owner's go-ahead: public)
