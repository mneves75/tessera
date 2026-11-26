# Security audit fixes (0.5.1)

The 2026-11-26 source security audit (standard profile, out-of-tree run record) raised candidate
weaknesses across Tessera's trust boundaries: T1 hostile document or folder bytes, T2 an enabled
plugin, T3 another local user, T4 model output. This feature fixes the ones whose fix is right
whatever the audit's independent validation decides, and the cheap hardening its hunters noted.
Fixes that change documented behaviour wait for that validation and are listed under Deferred.

Notepad++ compatibility is the product: no fix changes a Notepad++ format, menu table or the
behaviour a spec chapter cites from Notepad++ v8.9.9, except where a ticket says so.

## Tickets

| # | Ticket | Boundary |
|---|---|---|
| 01 | [Run: a URL target is never a document-folder path](issues/01-run-url-target.md) | T1 |
| 02 | [Links: re-check a file link after the question](issues/02-link-recheck.md) | T1, T3 |
| 03 | [Plugins: openFile asks before it looks; Deny is the default](issues/03-plugin-open-file.md) | T2 |
| 04 | [AI proposals show hidden characters](issues/04-ai-proposal-hidden-characters.md) | T4 |
| 05 | [Highlight Patterns: one budget per repaint](issues/05-highlight-budget.md) | T1 |
| 06 | [Find in Files: visit each folder once, bound each read](issues/06-find-in-files-bounds.md) | T1 |
| 07 | [XML readers: attribute and namespace bounds everywhere](issues/07-xml-bounds.md) | T1 |
| 08 | [Lexilla: LexAccessor never indexes past its buffer](issues/08-lexaccessor-clamp.md) | T1 |
| 09 | [Cheap hardening](issues/09-hardening.md) | T1, O1 |
| 10 | [Snapshot payload of a document closed with No is retired](issues/10-lifecycle-payload.md) | data |

## Rules for every ticket

- Tests follow AGENTS.md: measure the guarded code with `cccc --no-cache --min 0`; add a test only
  for code above cognitive complexity 5 or code that contains a regular expression. Otherwise
  prove the change with existing tests and say which.
- A vendored C/C++ change gets a `Tessera:` comment, a `docs/spec/portability-ledger.csv` row
  (5 columns) and an updated `SHA256SUMS` line; the crate's `tests/vendored.rs` must pass.
- The owning spec chapter or ADR gets the new rule in one or two sentences.

## Deferred until validation

- Refusing a file link whose target or an ancestor another user owns or can write; refusing by
  ACL execute bits or a per-file Open With binding (link candidate b).
- Restricting the Run dialog's bare-name lookup in the document folder (ADR 0019 behaviour).
- Filtering the plugin profile's `sysctl-read` (the environment-leak half is refuted locally;
  process enumeration remains) and plugin-store ACL rechecks.
- build.sh refusing a shared or `noowners` build root (the owner builds on such a volume).
