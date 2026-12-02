# Integration: file commands must go through Documents once M1 confines raw writes

Opened 2026-11-16, when M1 confined Zed's raw `Fs` mutations to Tessera's data folder and the
system temp folder (ADR 0018, m1i). On this branch, File > Rename, Move to Recycle Bin and Save a
Copy As are still `missing`. feat/command-wave (0.4.0) performs Move to Recycle Bin, Save a Copy
As and Open Containing Folder. Its fresh verify passed them in criterion 4.

When feat/command-wave and feat/m1-fix4 meet, every command that changes a user file other than
a document save is refused by `check_raw_path`. That covers trash, rename and the copy written by
Save a Copy As, if they reach `Fs`.

Done when:
- Each such command is a `Documents` method. It takes the door lock, checks and updates the claim
  table, and writes through `safe_save` where it writes bytes.
- Its existing tests and criterion 4 of the 0.4.0 verify still pass after the merge.
- A red-first test shows that each command goes through the method, and that a raw `Fs` call for
  the same path is refused.

## Status (2026-11-17)

M1 provides the two operations (`crate::fs::save_copy(buffer, destination, cx)` and
`crate::fs::trash(buffer, cx)`; ADR 0018 caller audit). Tests on a real user folder:
`save_a_copy_writes_what_save_writes_and_leaves_the_document`,
`save_a_copy_onto_another_documents_file_is_refused`,
`trash_moves_the_file_closes_its_tabs_and_releases_the_claim` (which also shows the raw
`Fs::trash` refused), `trash_is_refused_for_a_file_replaced_outside_tessera`,
`trash_is_refused_while_another_claims_the_file`. feat/m5-commands routes its two commands
through them. Rename is still missing and still owes its operation.
