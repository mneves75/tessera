# 03 — Security audit run 2 (full, deep profile)

Status: open
Type: audit
Owner: main session (parent); hunters and verifiers as fresh agents

- Skill: `security-audit`, full mode, profile `deep`.
- Output (outside the tree): `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/notepad++_macos/security-audit/run-2/`.
- Target: a `git archive` export of `572deb31` at `run-2/source-572deb31/`, so it stays frozen
  while this branch changes.

## Seeding from run 1 (`run-1/`, source ref `0cd89f90`, standard profile, 22 units)

- Run 1's 5 deferred units are current work:
  - Lexilla lexers past `lenDoc`;
  - UI-thread and shared-lock amplification;
  - `npp_regex` ranges that fall off a UTF-8 boundary;
  - Folder-as-Workspace surfaces;
  - auxiliary entry points.
- Each run 1 record whose relevant source changed between `0cd89f90` and `572deb31` gets a
  revalidation unit. `0cd89f90` is not on `main`, so diff a `git archive` of it, taken from the
  full-history bundle, against this export.
- Each prior covered unit whose source did not change gets an independent second pass (the deep
  profile's rule).
- New units cover layers run 1 did not:
  - Zed subsystems compiled in but meant to stay inert (extension host and wasmtime, language
    servers, the HTTP client, telemetry, auto-update, git);
  - the `vendor/zed` patches;
  - theme and UDL loading;
  - the Swift extensions' entitlements and bundle;
  - window persistence (new since run 1).

## Seats

- Hunters run as fresh Opus subagents and as Codex (`gpt-6.2-sol`, read-only sandbox).
- Every candidate's verifier is a fresh agent on the other model from its hunter.
- Phase 3 and Phase 5 use separate fresh agents (deep profile).
- Critic waves continue until a pass is clean.
- Budget: at most 70 agent invocations. Reserves go to critics and verifiers as the skill
  requires.

## Done when

- Both validators pass on `run-2/`.
- `REPORT.md`, `FINDINGS-DETAIL.md` and `NEEDS-VALIDATION.md` are written.
- Every confirmed finding has a ticket under `docs/specs/audit-0.6.0/issues/`.
