# Plugins: openFile asks before it looks; Deny is the default

Status: open
Type: security fix
Owner: executor

Two defects in the plugin host's `openFile` request (`crates/tessera/src/plugins/`):

1. The reply "already has a prompt open" is sent only after the path is canonicalized and
   checked, so a sandboxed plugin learns which paths exist by issuing requests while one of its
   prompts is up. Decision: check the one-prompt-at-a-time condition first, before any
   filesystem call, and give the same reply whatever the path is.
2. "Allow once" is the first answer, which gpui's macOS prompt makes the Return default, so
   Return grants an unsolicited request. Decision: Deny is the first answer (the Return default)
   and Escape also denies; reorder the answer indices and every test that names the answers.
   Confirm in `vendor/zed/gpui` (or the pinned gpui source) which answer macOS makes default and
   which Escape picks, and cite the line in the plugin spec chapter (`docs/spec/` plugin chapter
   or `docs/specs/m8-plugins/spec.md`). Tests: update the existing plugin tests; add one that a
   path request while a prompt is open gets the same reply for an existing and a missing path.
