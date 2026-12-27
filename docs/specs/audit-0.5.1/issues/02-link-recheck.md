# Links: re-check a file link after the question

Status: resolved
Type: security fix
Owner: executor

`crates/tessera/src/links.rs` decides `refused(&link)` before the "Open this link?" question
and opens `link` after the user answers Open without deciding again. While the question is up, a
target in a folder another user can write (for example `/Users/Shared`) can be swapped for an
application, a launching file type or an executable.

Decision: after the answer is Open, run `refused` again on a background thread. If it now
refuses, show the same "Tessera does not open this link." question with its reason and open
nothing. Otherwise, for a `file://` link, open the canonical path that check resolved (a
`file://` URL built from it), not the original text; other schemes open as today. Keep the
question's text unchanged. Update CFG-DEV-8 in its spec chapter with one sentence. A test in the
existing links test module: a link whose target becomes a folder (or a `.app`) between the
question and the answer is refused and nothing opens.

## Answer

Rechecks confirmed `file://` links on the background executor after the user answers Open and opens only the verified canonical `file://` URL (or shows the refusal prompt if newly refused or unresolved). Also checks ACL-aware effective execute permission (`libc::access(..., X_OK)`) alongside POSIX mode bits. Updated `docs/spec/03-editing.md` (CFG-DEV-8).

Verified on host:
- `cargo test --locked --offline -p tessera -- links::` (all passed, including `a_file_link_is_checked_again_after_confirmation`)
- `cargo clippy --locked --offline -p tessera --all-targets -- -D warnings` passed
