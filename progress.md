# Progress — Tessera 0.2.2

Released as `v0.2.2` (`80e2e04`) on `main`, 2026-11-13 (`v0.2.1` = `7c066a7`, `v0.2.0` = `cdcedfb`). Check results: `tests.json`, written by `./init.sh`. Evidence per commit:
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
- [x] K7.2 (`49d0c25`): name binding, owner-only on group refusal, exclusive "Create it?",
      ignore-ownership volumes; installed as build 78, live save checked

- [x] Final Codex review of K7–K7.2: residuals N4, N5, N6, F6, F7 recorded in VIEW-EXT-1;
      hardening criteria H1–H7 frozen in the verification record

- [x] K8 (`df0a2f7`): N5, N6, H-14, MAC-REST-1, `init.sh` build root
- [x] Verification round 4 on `1d73c70`: FAIL on A4 (7-digit line/column at 400 pt clips the
      encoding), H7 BLOCKED (tests.json provenance); everything else PASS. Loop exhausted.
- [x] Gate acceptance 2 on `1d73c70`: PASS; G1, G2 confirmed Medium
- [x] Owner records: SEC-16 signed off; SEC-12/17/21 waived until distribution; `SECURITY.md`

- [x] A4 correction (`87ba8e2`): two more give-way steps; 9-digit line/column fit at 400 pt
- [x] Lexer fuzz harness empties the undo buffer (`98ac11e`); 1800 s per harness clean
- [x] `tests.json` from `./init.sh --app --fuzz 60` at `9af5ac5` (H7); installed build 89
- [x] Private repository github.com/mneves75/tessera; SEC-20 waived until it goes public

- [x] Verification round 5 (Codex): 17 PASS, A4 live BLOCKED by the locked screen; round 5b
      (Claude Fable 5.2, Codex out of quota): A4 live PASS on build 90
- [x] Security gate on `cdcedfb`: WAIVED (Codex acceptance PASS; waivers SEC-11 remainder,
      SEC-12/17/20/21)
- [x] `main` and tag `v0.2.0` at `cdcedfb`; `spec/v8.9.9` deleted; installed build 90 (ad hoc)

- [x] K9 (`095a8cb`): a kept deletion is recreated owner-only; fixes G1 and G2
- [x] K10 (`5ff83b9`): the replaced file's ACL goes on the staged file before its bytes;
      narrows N4 (a `noowners` image showed macOS enforces ACLs there)
- [x] Verification round 6 on `5d41f29`: 18 PASS, A4 dark BLOCKED; round 7 on `7c066a7`: 19 PASS,
      K10 FAIL on a wrong ticket sentence, ruled a spec error by the owner (ticket corrected)
- [x] Security gate on `7c066a7`: WAIVED (acceptance PASS, Claude Fable 5.2); waivers renewed for
      0.2.1, SEC-16 re-signed; F6 disproved on local volumes, F7 disproved
- [x] `main` and tag `v0.2.1` at `7c066a7`; installed build 99 (built from the gated tree)

- [x] A10 resolved (2026-11-13): in 0.2.1 the tab closed on any non-Yes ending, and New during the
      question hosted its busy alert on the question's own sheet; 0.2.2 removes both routes (record)
- [x] A10 investigation: round 6's closure not reproduced (12 tries of mine by AXPress and real
      keys, after round 6's own 5), but a
      deterministic prompt-gate defect found: a question hosted on an error alert was destroyed
      with it and the gate stayed held (New, Close, Save, Quit refused). Fixed test-first in
      `ef086c0` with the Keep question's fail-safe mapping and a silent New; live re-check passed
- [x] Independent review (Claude Fable 5.2): an Open or Save panel begun over an alert never
      appears, so the AppKit-queue approach would have wedged ⌘O and Save As; prompts now wait for a
      free workspace window (`221acda`, `ce66c34`); re-review PASS; live ⌘O-behind-alert check passed
      on build 105
- [x] Verification round 8b (Codex): 12 PASS; round 8d (Codex, live): the other 11 PASS, K10
      against the corrected ticket included (round 8c discarded: not run on a different model)
- [x] Security gate on `80e2e04`: WAIVED (Codex acceptance); waivers renewed for 0.2.2, SEC-16
      re-signed on its exact text
- [x] `main` and tag `v0.2.2` at `80e2e04`; installed build 106 (built from the tag)
- [x] MAC-CHROME-1 contrast check for inactive tab titles added to `SnapshotTests` (after the tag)

## Next

- N4, N4-K, N4-S (ownership-ignoring volumes) and F6 on network volumes stay needs-validation:
  the owner accepted them as recorded limits on 2026-11-12 (VIEW-EXT-1 "Limits"); a two-user
  disk-image test would resolve them
  (re-confirmed 2026-11-13: kept as accepted limits, no second macOS user or network share; the
  test needs a change outside the repository)
- [x] Coverage: the non-ENOENT refusal in `FileBinding.destination` now has its own test
      (`aDestinationThatCannotBeCheckedIsRefusedNotTakenAsAbsent`; fails with the refusal removed)
- [x] Coverage: the staged file's own ACL clear has its own test (`theStagedFileClearsItsOwnACL`,
      through the new test hook `DocumentIO.Step.stagedFileCreated`; fails with the clear removed).
      Not in 0.2.2: the next release's gate covers it
- [ ] Before any distribution or a public repository: resolve or renew the waivers
      (Developer ID signing and notarization need the owner's credentials)

## Blocked on the owner

- Waivers SEC-11 (remainder), SEC-12/17/20/21 expire before any distribution or a public
  repository

## Later milestones

- M2b app integration and its six recorded core defects; M3a search (Boost.Regex advisory
  OSV-2024-914 becomes relevant there); upstream reports for the six vendored sanitizer findings
  (needs the owner's go-ahead: public)
