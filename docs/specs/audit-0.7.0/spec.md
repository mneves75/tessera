# Security audit fixes (0.7.0)

The 2026-11-30 source security audit (standard profile, source ref `1fad0497`, out-of-tree run
record `~/security-audit-skill/tessera/run-1/`) covered 19 units: 16 hunted, 3 deferred by the
40-agent budget (`find_in_files`, the folder/project panels, and session/rescue plus the Zed
patches). It left 11 records: 2 independently confirmed and 9 `needs_validation` whose blockers
were runtime facts (file modes, an OS sandbox, npm behaviour) rather than source doubt. This
release fixes all 11. Each fix carries a regression test that fails on the audited commit, except
where noted.

## Decisions (one per record)

| Record (fingerprint, shortened) | Decision | Proof |
|---|---|---|
| `agent_panel.sandbox.agent_home_missing_0700_permissions` | `AgentHome::prepare`, `<data>/run-tmp/<run>` and `run_workspace`'s run folders go through `run_workspace::create_private_dir`: each missing component created `0700`, every existing component refused unless it is this user's (or root's) and not group/other-writable without the sticky bit, the leaf `fchmod 0700` and its ACL cleared. | `prepare_creates_every_folder_owner_only`, `a_private_folder_is_created_or_narrowed_and_never_follows_a_link`, `a_private_folder_refuses_a_parent_another_user_could_write` |
| `agent_panel.sandbox.macos_unscoped_user_preference_read` | `MAC_TAIL` no longer grants `user-preference-read` or a `cfprefsd` Mach lookup. An agent that needs `UserDefaults` fails instead of reading every app's plist. | `codex_profile_reads_no_user_preferences` under the real `sandbox-exec`, with an allow-all control; `profile_does_not_open_the_users_preferences` |
| `agentnotes-routes-nova-unconfirmed-vault-write` | `agentnotes://nova` opens a pt-BR confirmation modal that shows the title and a bounded body preview, refuses a second link while one waits, and writes only after "Criar"; the app's own `agentnotes new` still writes directly. | `routes_abrir_nova_and_buscar_act_on_the_vault` asserts the note does not exist before the confirmation, a second link cannot replace the pending modal, and only the confirmed note is written |
| `agentnotes/ops::trash-unhardened-trash-dir-mode-acl` | `ops::trash` uses `run_workspace::private_trash` (no link, owner check, `0700`, empty ACL) before `trash_bound_into`. | `trashing_narrows_a_permissive_trash`, `the_vault_trash_is_narrowed_before_a_note_lands_in_it` |
| `crates/agent_panel/src/install.rs:EgressProxy-unauthenticated-loopback-slot-exhaustion` | The proxy mints a 128-bit token, requires `Proxy-Authorization: Basic` (constant-time compare), gives each request one 15 s deadline (a trickle cannot renew it), and takes a tunnel slot only after authentication and an allowed target. npm reads the URL from `npm_config_https_proxy`/`npm_config_proxy` in its environment, never argv. | `the_proxy_refuses_a_request_without_its_token`, `the_proxy_refuses_a_connection_over_its_limit`, `a_request_gets_one_deadline_not_one_per_read`, `npm_runs_with_none_of_the_users_npm_setup`, `the_proxy_answers_403_to_anything_else_and_is_gone_when_dropped`. Checked against npm 12.2.3: a real `npm view` sent `Proxy-Authorization: Basic …` from the environment URL. |
| `crates/agentnotes/bundle.sh:build-root-and-staging-unchecked-before-sign` | `bundle.sh` carries `build.sh`'s `check_private_dir`/`check_private_file`/ACL/ancestor checks for the build root, target folder, its profile subfolders and the binary, and stages with `mktemp -d`. | `tests/scripts_test.py::test_agentnotes_bundle_refuses_a_writable_build_folder` (0777 root, 0777 target, symlinked root). The pre-fix `sandbox-exec` confirmation is in the run record (`v-06`). |
| `notes_core.import.has_secret.table_cell_credential_bypass` | `credential_value` treats the table cell delimiter as decoration | `a_credential_in_a_table_cell_is_flagged` |
| `notes_core.import.sanitize_folder_path.case_sensitive_trash` | Reserved folders are matched case-folded and NFC (`i`, `files`, root `Trash`), as `run_workspace::exclude::is_trash` does. | `reserved_folders_and_bidi_marks_never_reach_a_snapshot_path` |
| `notes_core.import.sanitize_path.relpath_disallowed_chars` | The import sanitizers drop the same controls, bidi/zero-width marks and slash/dot lookalikes that `RelPath` refuses, so a flagged note cannot brick `agent-exclude.json`. | `reserved_folders_and_bidi_marks_never_reach_a_snapshot_path` |
| `preview.parse:gif_decoded_bytes/zero_frame_oom_bypass` | The decoded-size count starts at the canvas buffer `image`'s iterator allocates before the first frame, then adds each frame as before. | `a_gif_that_decodes_too_large_is_not_previewed` gains the 17-byte zero-frame 8192×8192 GIF; `gif_decoded_bytes` returns >128 MiB for it |
| `run_workspace/apply::write_agent_copy-drops-note-permissions` | `write_agent_copy` forwards the conflicted note's `FilePermissions` into `FileBinding::Absent::previous`, as `agentnotes::conflict` already did. | `ae3_conflict_when_the_caller_reports_unsaved_edits` (0600 note, copy 0600) |

## Carried blocker from the 0.7.0 gate

The deploy gate at `fbc9bf1c` blocked on AN-08, which this audit's 11 records did not include:
moving a nested note to root `Trash/` lost the folder its relative attachment links resolve
against, so an attachment only that note used could enter a later vault snapshot. The move now
records the original folder in `.agentnotes/trash-context.json` (mode `0600`, written by the
Library move under the vault lock and by the Aplicar caller under it, removed on undo/restore;
canonical paths, a stale same-named entry overwritten, and the note put back if the write
fails), and the Trash scan resolves each note's links through it.
A record that cannot be written puts the note back, so neither the move nor the index is half
done. Proof: `a_nested_trashed_note_keeps_its_exclusive_attachment_out` (fails with the context
disabled), `trashing_a_nested_note_records_where_it_lived`, and the existing Trash attachment
test as the root-note control.

## Verification

- `cargo test --locked --offline -p notes_core` — 58 passed; the wall-clock budget test failed
  under host load (build 6.4 s against a 1.5 s budget; 3.9 s user CPU).
- `cargo test --locked --offline -p run_workspace` — 77 passed.
- `cargo test --locked --offline -p safe_save` — 132 passed.
- `cargo test --locked --offline -p agent_panel` — lib 72, `adversarial_review` 9,
  `enforced_macos` 3, `install` 11, `install_live` 1, `policy` 3, `refusals` 1, `run` 10,
  `views` 14; all passed.
- `cargo test --locked --offline -p agentnotes` — 119 passed.
- `cargo clippy --workspace … -- -D warnings` (changed crates, all targets) and
  `cargo fmt --all -- --check` — clean.
- Not run in this session: `./init.sh --app` (the host was at load average >400 from other
  sessions building `tessera-v060` and `devtrim`). The release gate result is recorded with the
  release, not here.

## Residuals

- Residual 20 is rewritten: the proxy is authenticated; a local user can still open the bounded
  pool of unauthenticated connections (32 × 15 s), which can refuse npm's own connection while
  they last. Availability only; no data access.
- Residual 22 gains the macOS preference boundary: no `user-preference-read`, no `cfprefsd`.
- Residual 12 now says the GIF cap counts the canvas buffer.
- Tessera's own data folder is hardened at startup (logs and databases, not only the agents'
  homes); a folder another user owns, a symlinked data folder, or a non-sticky parent others
  can write, refuses to start.
- Residuals 36–40 and the deferred coverage units are unchanged and still listed in
  [docs/SECURITY.md](../../SECURITY.md).
