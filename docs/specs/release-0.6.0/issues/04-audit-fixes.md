# 04 — Audit fixes

Status: done (2026-11-29; audit tickets 01–05 merged into feat/v0.6.0 at 12874f33, each reviewed by Codex gpt-6.2-sol; the scoped diff audit and `mneves-security` run on the release SHA under ticket 07)
Type: security
Owner: executors from per-finding specs; review on the other model
Blocked by: 03

For each confirmed finding:

- a failing test first;
- the smallest fix at the last trusted decision point;
- the test passing afterwards.

`needs_validation` records get the local check the audit names. The parent may run it only inside
the skill's sandbox rules, or it stays open. Hardening notes that cross no boundary are listed and
skipped.

The fix delta then goes through:

1. a scoped diff audit;
2. `mneves-security` on the exact release SHA, with its verdict in `.scratch/security-gate/<sha>/`
   in the main checkout.

The tag waits on both.
