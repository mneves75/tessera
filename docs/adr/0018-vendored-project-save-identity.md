# ADR 0018 — Vendored `project`: every save carries its buffer

Status: accepted, 2026-11-16 (owner decision; ticket
[save identity](../specs/m1-encodings/ticket-save-identity.md)).

## Context

Zed v1.28.1's `LocalBufferStore::save_local_buffer` (`crates/project/src/buffer_store.rs:389-455`)
reads the buffer's rope, line ending, encoding and BOM flag and its version in one synchronous turn
(`:402-406`), then calls `Worktree::write_file`, which reaches `Fs::save` or `Fs::write` with only
the path and the bytes (`crates/worktree/src/worktree.rs:1845-1883`). Tessera's `Fs` had to guess
which document a write was for: from the bytes (a BOM or UTF-16 tag) and from whichever document
owned the path when the write arrived. A write held across an ownership change (a Save As that moved
the buffer, a twin document opened on the old path) was then written in another document's format,
or raw. Four fix rounds on that inference failed review (Codex m1c-m1f).

## Decision

Vendor `crates/project` and add one hook to `save_local_buffer`: a gpui `Global`,
`BufferWriter`, which, when set, is called in place of `worktree.write_file` with the buffer entity,
the worktree, the relative path and whether the save is a Save As. Its result includes the file and an opaque guard Zed keeps through adoption. Tessera's writer reads the
buffer's snapshot and format in the same synchronous turn as Zed's `version`, encodes with
`npp_core::doc::encode`, writes through the one door shared with `Fs` (`safe_save`), and then repeats
`write_file`'s tail (`worktree.rs:1885-1917`) to return the `File`. Unset, upstream's call stands.
It is a `Global`, not a static, because tests share a process.

- A second `Global`, `BufferLoads`, is called in `LocalBufferStore::open_buffer` before
  `worktree.load_file` with the file's absolute path; what it returns lives until the load has
  added the buffer or failed (Codex m1h). Tessera claims the file for that long, so a write cannot
  land between an open's read and its document, while a project search, which reads through the
  same `Fs::open_sync` (`project_search.rs:838`) and builds no buffer, claims nothing.
- `vendor/zed/project/` is upstream at the pinned tag byte for byte, without the `LICENSE-GPL`
  symlink, plus `vendor/zed/project.patch`; `tools/vendor_zed.py` builds both vendored crates the
  way ADR 0016 describes for `language`, and `--check` fails on any difference.
- `Fs::save` and `Fs::write` refuse a path an open document owns, so a save that bypasses the hook
  is refused, never written raw.

## Rejected

- **Inference in `Fs` from bytes and path ownership** (the 0.3.x design): a delayed write has no
  identity left by the time it arrives.
- **Vendoring `worktree` and passing an id through `write_file`.** The same patch size in a crate
  with more dependents, and `project` still decides which buffer is saved.

## Raw-mutation boundary (owner decision, 2026-11-16; m1i)

Zed's raw `Fs` mutations are confined to the resolved Tessera data folder (the
`TESSERA_DATA_DIR` override or `~/Library/Application Support/Tessera/zed`, set in
`main.rs` before any Zed paths initialize) and `std::env::temp_dir()`. A user-file
mutation is refused even when no document has it open. The error names its path:
“Tessera doesn't let Zed change user files”. Resolving existing ancestors prevents
an internal symlink or `..` from granting access to a user folder. Within the two
internal roots, open-document and pending-load claims still protect documents:
opening a document in a temporary folder must not make its bytes raw-writable.
There is one shared boundary, rather than separate mutation-specific ownership
rules. Document saves continue through the identity-bearing writer and safe_save.

The alternative was to retain arbitrary raw user-file mutations and add more
per-method ownership checks. It leaves unrelated Zed operations competing with
save adoption and buffer construction; confinement removes that surface.

### Caller audit at Zed v1.28.1 (`e8bc16a`)

Audit: `rg` across `crates/tessera`, then the normal macOS dependency graph from
`cargo tree --offline -p tessera --target aarch64-apple-darwin --edges normal`,
and the linked Zed source crates. Line references below are upstream unless
marked vendored. Test-only calls are exercised by tests, not product features.

| Caller | Mutation / feature | Outcome |
| --- | --- | --- |
| Tessera `fs.rs` | All raw Fs entry points; `seams.rs` delegates in tests | One internal-root boundary; user mutations return errors. Raw git init/clone/config and trash restore are confined too. |
| `project/buffer_store.rs:389-455`, `worktree/worktree.rs:1845-1917` | Save, Save As, Save All, close/quit save | BufferWriter bypasses raw Fs; preserved through safe_save. |
| `worktree/worktree.rs:1778-1805,1921-1970`, vendored `project/worktree_store.rs:630-706` | Project create, copy, rename, delete, trash | User paths refused. Project panel is not linked or initialized by Tessera; no performed Notepad++ command uses these paths. |
| `workspace/workspace.rs:11646-11665` | Create/open Zed configuration files | Tessera's config/keymap paths are below its data root; allowed. Arbitrary user destinations refused. |
| `settings/settings_store.rs:591-597` | Settings atomic writes | Global config below Tessera data root allowed; local project settings outside it refused. Static key bindings are loaded by Tessera. `settings_file.rs:82` creates a symlink only in a test. |
| vendored `project/lsp_store.rs:3829-3938` | LSP workspace edits: create, rename, delete | User raw operations refused. Text buffer edits still save through BufferWriter. Tessera trusts no folder, disables LSP, and performs no Notepad++ LSP file operation. |
| vendored `project/git_store.rs:9576` | Remove a Git worktree | User paths refused; no performed Notepad++ Git command. Repository Git subprocess operations do not use Fs and are not made safe by this boundary. |
| `search/project_search.rs:838`, `:6507` | Search / Replace in Files | Search reads only; replacement edits buffers and saves through BufferWriter. `remove_file` at 6507 is a test. No raw user mutation required. |
| vendored `project/prettier_store.rs:922-941` | Formatter installation/config | Internal roots allowed; external paths refused. Node runtime unavailable; formatter downloading off. |
| vendored `project/agent_registry_store.rs:372-538`, `agent_server_store.rs:1104-1412` | Agent caches/installations | Internal roots allowed; network blocked, these services not initialized. Tessera AI uses pi RPC instead. |
| `dap/adapters.rs:290`, vendored `project/debugger/dap_store.rs:217` | Debug adapter cache cleanup/install | Internal roots allowed; debugger not initialized by Tessera. |
| `extension/extension_builder.rs:107`, `extension_resources.rs:10-101` | Extension build/copy resources | Internal roots allowed. Extension host and dev_container are not in Tessera's linked graph. Their archive/download callers cannot execute here. |
| `fs/fs.rs:3619-3630` | Recursive copy helper | Every recursive mutation re-enters Fs and the boundary. |
| Tessera `menus.rs`, `docs/spec/command-coverage.md` | File > Rename, Move to Recycle Bin, Save a Copy As | All three were already **missing/disabled** at d930af6; none had an Fs caller to migrate. This fix does not silently disable a performed feature. |

No performed Notepad++ feature was found that requires an unrouteable raw user
mutation. Future document rename/trash/copy implementations must be explicit
Documents operations under the save door, with claim updates; enabling a Zed raw
command is not an implementation of those features.

### Ownership lifetime

BufferWriter returns `(File, opaque guard)`; Zed holds the guard through
`file_updated` and `did_save`. Dropping it at any point releases only its save id,
including after a successful writer tail. A load likewise has a unique id and
blocks every writer until it registers or ends. File identity (`safe_save::FileId`)
uses the nearest resolvable ancestor when a parent was deleted, NFC normalization,
and the volume's case-sensitivity probe.

### Claims: what a write is refused on (owner decision, 2026-11-16)

Every claim (an open or loading document's name, a Save As not adopted yet) also
remembers the file its name stood for when Tessera last read or wrote it: a
`FileId` from the bound read itself (`FileId::bound`, the inode the read read, so a
rename between the read and its decode cannot move it), taken after each write
through the door, and at adoption. It is refreshed when a reload or adoption re-reads or rewrites the file,
and is `None` if the name did not resolve then. Under the door lock, a write is
refused if its target is any of these:

- (a) the file an open or loading document's name resolves to now;
- (b) the file that name resolved to when Tessera last read or wrote it (the
  remembered place);
- (c) a folder that holds (a) or (b);
- (d) the literal name itself.

A target that cannot be resolved is refused to everyone, its owner included. A
document writes its own file even while another document claims it too (one file
open in two windows), but only through (a) or (d): its name, literally or resolved
now. A match only through its remembered id never exempts it. The file system reuses
inodes, so a deleted file's inode can come back as an unrelated file another
document has open, and that document's claim must still refuse the write
(handled: `m1i_a_reused_inode_grants_no_ownership`). A
remembered id matches by place, or by inode while that inode still exists
(`FileId::is`). A save swaps a new inode in, so (b) follows Tessera's own last
write, not the file first opened. Folder containment (c) is checked along the
remembered location, so a remembered file another program moved into a different
folder is matched as that file, not by the folder now holding it.

Tessera does not follow dangling links to guess where a name would lead. Doing so
gave a partial link-chaser with known holes (a dangling parent folder, a 32-link
chain).

Limits:

1. Another program can still redirect a document's name, after Tessera's read, to a
   file Tessera then writes for another document (for example a dangling link to a
   file a Save As creates). The document's view never changes, and its next save
   refuses because its binding no longer matches.
2. Another program can retarget a link between the claim check and the write. The
   door lock serializes only Tessera's own operations.
3. Closed in M2 (Codex review of 96ea6be, P1; deferred by the owner on 2026-11-17):
   two loads of the same path shared one remembered id, and a later load's pending
   read replaced an earlier one's. `open_sync` carries only a path, so a read still
   cannot be matched to its load without a hook in the vendored `project`. Instead
   each load of a path keeps every file read there while it loads (a claim too many
   is safe, a lost one is not). A read made while a load of the path waits is a
   load's read and is never superseded. Any other read (a project search's) is
   superseded only by the same bytes of the same file, never by the same text
   alone. An open adopts the newest load's read with its buffer's text. When
   another load's read of that text has other bytes or another file (I in UTF-8, J
   in UTF-16), which one built the buffer is unknown. Every such read is then
   contested, and no document adopting one is bound, so K1 refuses its save (Codex
   review of 23369d5, finding 3). Their formats are a guess between the
   candidates; their bindings are not. Tests: `two_loads_keep_their_own_reads`,
   `opens_of_equal_text_keep_their_own_files`.
4. Closed in M2 (same review): a reload's newly read file was unclaimed until
   adoption. Load-door reads now take the door lock, as opens do, and each reload
   read and not yet adopted is a claim of its document remembering the file read
   (`State::claims`). Its K1 binding takes effect only on adoption, so a reload Zed
   abandons (ADR 0016) leaves the old binding. Adoption, an abandoned or superseded
   reload and the buffer's release end the claim; a superseded reload whose read
   finishes after its successor's end keeps its claim until the next reload ends
   or a buffer is released. `load_bytes` also names only the path, so the read goes
   to every document on it, and each adopts the newest read with its own text; one
   with no read of its text keeps the old binding, so its save is refused. A read
   serves one reload, so its adoption ends every document's copy of it. Only a
   document whose buffer has a reload in flight (`Buffer::is_reloading`, a hunk of
   the vendored `language`) can adopt a record. So whenever a reload ends, taken or
   abandoned, and whenever a buffer is released, every document with no reload in
   flight drops its records (Codex review of 23369d5, finding 4). A twin that never
   reloads keeps none, however many reads or superseded reloads came first. A
   reload that fails after its read stays in flight to Zed until the next one, so
   its records last until then: a claim too many, never one too few. Tests:
   `reload_records_end_with_the_reload`,
   `a_reload_files_nothing_for_a_twin_that_never_reloads`,
   `a_reload_claims_the_file_it_read`, `abandoned_reload_keeps_the_old_binding`,
   `adopted_reload_rebinds_so_the_next_save_lands`,
   `one_file_in_two_windows_reloads_into_both`.
5. Closed in M2 (Codex review of 0d335d2, finding 1): K1 bindings were kept per
   path, so with one path open in two documents a save was checked against the file
   read or written last at that path, whichever document it was for: after A
   abandoned a reload and B adopted J, A's save overwrote J. Each document now keeps
   the binding of the bytes it shows (`Documents::save_binding`): its open's read, its
   adopted reload's, its own last write, or the binding a Save As write left with the
   file Zed gives it. A document whose path has no binding is refused. Writes that
   are no document's save keep the per-path binding. Every read and landed write is
   stamped from one sequence under the door lock, and adoption never replaces a
   newer binding or place: a reload read before the document's own save is adopted
   without its binding (finding 3). Tests:
   `a_twin_adopting_a_reload_leaves_the_other_bound`,
   `one_file_in_two_windows_saves_from_each`,
   `a_reload_read_before_a_save_does_not_rebind_over_it`.
6. Closed in M2 (Codex review of 23369d5, finding 1): a save checked its frozen
   bytes against the document's binding only when they reached the door, so a
   reload adopted in between (I replaced by J) let bytes made from I overwrite J.
   Each document counts the reads it adopted in place of its text, and each save
   records that count when its bytes are frozen. A save whose count is stale is
   refused. The document's own writes do not count, so two queued saves of one
   document still land in turn. Test: `a_queued_save_does_not_borrow_a_later_reload`.
7. Closed in M2 (Codex review of 23369d5, finding 2): a path change with no Save
   As behind it (a rename Zed reports) is followed only onto the file the document
   remembers (`FileId::is`). A file another program put at the new name before Zed
   reported the rename was never read, so the old binding stays, and K1 refuses the
   save by name and inode. Tests: `a_rename_does_not_bind_an_unread_replacement`,
   `a_followed_rename_saves_under_the_new_name`.

Caller note: `Documents::claimant` (the door's writes, raw mutations, `begin_save`)
and `open_elsewhere` (Save As's "The file is already opened.") apply the same
rule. A new operation that changes a user file takes a claim the same way: a
remembered `FileId` taken under the door lock when it reads or writes.

Archive extraction remains refused even inside the allowed roots: a streaming unpack
can encounter a document opened after the initial check, and individual entries do
not re-enter Fs. Thus confinement does not subsume that special case. There is no
linked/initialized archive caller in Tessera, so retaining it breaks no performed
feature. No tests were deleted; the existing raw-directory test now expects the
shared boundary to refuse even an idempotent create of a claimed folder.
