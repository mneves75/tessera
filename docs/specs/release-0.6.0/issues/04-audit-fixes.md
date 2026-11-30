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

## Release integration review (2026-11-29)

Codex gpt-6.2-sol (high) reviewed the integrated range, then reviewed the fixes. Opus 5.5 wrote
the fixes. Each red result below was taken on the unfixed code.

Round 1, `572deb31..4e2f47bb`, "patch is incorrect", eight findings:

| Finding | Outcome |
| --- | --- |
| P2 `commands/run.rs`: a `file:` URL in the Run dialog skipped `checked_document` | fixed `a406acc8`; `a_file_url_passes_the_file_link_check` was red: `Opened("FILE:///Applications/Tessera.app")` |
| P2 `plugins.rs`: `Launch::spawn` held the launch mutex across `Plugin::start`, so Quit, Disable, Restart and Rescan waited on the UI thread | fixed `ee2a5329`: the start runs with the lock released, and a stop that arrived meanwhile kills the new plugin; `a_stop_does_not_wait_for_a_start_in_progress` was red: `Err(Timeout)`; `a_plugin_started_after_its_stop_is_killed` runs a real start through the late cancel, red without its kill: `Ended(Some(0))` |
| P3 `links.rs`: a URL over 2 KiB on a line over 64 KiB loses its underline once its scheme scrolls out of the window | accepted; recorded in audit ticket 05's residuals |
| P2 `tessera_tools.rs`: one killpg before a text filter's reap can miss a child forked mid-signal | fixed `5996497a` and `4c0e66ad`: SIGKILL repeats until the shell has exited (an unreaped exit, `WNOWAIT`) and is alone in its group, for at most 500 ms; existing `a_filter_leaves_no_member_in_its_process_group` |
| P2/P3 `tools/sweep/sweep.py`: any Exit status passed, `docs()` ignored the listing status, cp950/gbk fixtures were ASCII, a run id could be reused | fixed `03ab310c` and `fe1efbb6` |

Round 2, `4e2f47bb..0afdca37`, "patch is incorrect", three findings:

| Finding | Outcome |
| --- | --- |
| P2 the filter drain stopped on a one-member snapshot while the shell could still be forking | fixed `4c0e66ad`, the shell-exited condition above, as `plugin_rpc`'s `Child::finish` drains a plugin's group |
| P3 `file://localhost/…` opens | no change: RFC 8089 §2 names `localhost` this machine, a document's link reads it the same way (`links.rs`, `FILE://localhost` test), and `checked_document` still runs; pinned in `15de80be` |
| P3 the Shift JIS fixture fell back to single bytes | fixed `fe1efbb6`: every multibyte codec gets a fixture holding a two-byte character (`E3 7A` for Shift JIS) |

Round 3, `0afdca37..0761e6bc`: "patch is correct" (0.93), no findings.

Residuals:

- Disable deletes the plugin's copy under `folder::store_lock()` on the UI thread
  (`plugins.rs`, the Disable path), and a start holds that lock from its last check to its spawn,
  so a Disable during a slow start still waits for it. Deleting the copy later would reopen the
  race the lock closes, where a quick Enable's new copy is the one deleted (main session decision
  5, 2026-11-19).
- The fork race in the filter drain has no deterministic test; the existing group test covers the
  drain itself.
