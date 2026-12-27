# Duplicate a note while the source name changes

[duplicate](../../../crates/agentnotes/src/ops.rs) takes the vault lock through
`NoteMove::begin`, reads the source, covers the destination and publishes the
copy before releasing the lock. A concurrent rename can replace the source
before or after this sequence. The copy must carry the exclusion policy of
the bytes actually copied.

Run `docs/formal/check.sh docs/formal/vault-duplicate`. The normal configuration
exits 0. The negative control exits 12. It reads the private bytes, lets a
rename replace the source with a public note, then locks and publishes with
the new note's policy. The test
`duplicate_checks_the_lock_before_reading_and_keeps_folder_mode` checks the
ordering using a missing source and a held lock.

This finite model covers one successful copy, one replacement and an initially
unused destination. It assumes cooperating writers. [VaultMove](../vault-move/README.md)
separately covers rollback, failure and durable exclusion changes.
