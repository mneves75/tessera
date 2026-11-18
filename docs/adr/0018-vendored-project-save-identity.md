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
| Tessera `fs.rs` `save_copy` (Documents `copy_of`, `Door::write_copy`) | File > Save a Copy As (`NppCommands.cpp:452-454`, `NppIO.cpp:2048-2055`, `Buffer.cpp:1706-1710`) | A Documents operation, not raw Fs: the buffer is encoded as Save encodes it and written through safe_save under the door lock. The destination is bound once there, afresh (`FileBinding::destination`; a name copied to before may name another file by now, Codex on d82a7e1, P2), and that one binding decides everything; a path never decides who owns a file (Codex on d82a7e1, P1). It is the document's own file only when it is the entry the document is bound to, by its own binding: every document keeps the binding of its own last read or write (`Document::binding`, keyed by its buffer), so another window's read of the same path never rebinds it (Codex on 97c9b96, P1): the same folder, inode and final name, or that name found deleted in that folder (`is_entry`). Otherwise the claims are checked against its inode (`Documents::copy_claimant`) and any other document's claim refuses it (Save As's rule); its own file is allowed through any name, a link included. `write_atomically` writes to that binding, so a link put at the name after the check is a change K1 refuses (Codex on 5b3d6b3, P1). Written over its own file, the document's binding and remembered id move to the file written, so its next Save and a later copy through the same link meet the new inode (Codex on 5b3d6b3 and d82a7e1, P2). Tessera's own write (a Save or a Copy through the door) rebinds every document bound to the entry it replaced (same folder, inode and name: one file open in two windows); a read never rebinds another document. The source's path, unsaved state, format and title do not change; no claim is taken. |
| Tessera `fs.rs` `trash` (Documents `sole_claimant`, `Door::trash`) | File > Move to Recycle Bin (`NppIO.cpp:2346-2380`, `Buffer.cpp:1185-1208`) | A Documents operation, not raw Fs, and no trash-rs: under the door lock, only when the document is the file's sole claimant, `safe_save::trash_bound` works through descriptors and never looks a path up after its check (Codex on d82a7e1, P1). It opens the entry's folder (`O_NOFOLLOW_ANY`) and checks the entry there without following: a regular file must be the bound file in the bound folder; a link must lead to the bound file, and the link is what goes (a link's target is fixed for its inode, so a relative link is never resolved again from the Trash; Codex on d82a7e1, P2). It opens the Trash of the file's volume by descriptor (`~/.Trash` opened `O_NOFOLLOW` from the home folder's `O_NOFOLLOW_ANY` descriptor, or `<f_mntonname>/.Trashes/<uid>` created 0700; a folder this user owns on that volume; otherwise refused, never a path-based fallback; Codex on 97c9b96, P2), renames the entry there with `renameatx_np` `RENAME_EXCL` under the first free Finder-style name ("a 2.txt", the stem cut at a UTF-8 boundary to fit `NAME_MAX`; Codex on 97c9b96, P3), and checks what arrived by `fstatat` without following against the entry checked. A mismatch is renamed back (`RENAME_EXCL`) and refused; if the name was taken by then, it stays in the Trash and the error names it (`NotPutBack`). No private folder exists at any step, so a crash leaves the file at its name or in the Trash (Codex on d82a7e1, P2). A volume without `RENAME_EXCL` (ENOTSUP) is refused with "its volume cannot move it without risking another file there", and so are its rollback and restore: no plain-rename fallback (Codex on 97c9b96, P1). The document (its own binding and claim) is dropped only after the move, and its tabs close in every window without asking. The door gives its own `TrashId` (a version range Zed's `RealFs` slotmap never reaches), recording the moved entry's identity and the identity of the folder it left; `Fs::restore` checks both by descriptor (ESTALE refuses) and puts it back with `RENAME_EXCL`, refused while a document claims the path (Codex on 97c9b96, P2). Limits 5 and 6 below are accepted. Finder's Put Back has no record of where the file came from (Tessera writes no `.DS_Store`). File > Rename stays missing. |

No performed Notepad++ feature was found that requires an unrouteable raw user
mutation. Save a Copy As and Move to Recycle Bin are explicit Documents operations
under the save door (rows above); a future Rename must be one too, with claim
updates. Enabling a Zed raw command is not an implementation of those features.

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
   door lock serializes only Tessera's own operations. Save a Copy As and Move to
   Recycle Bin close this for themselves: a copy writes only through the binding it
   checked, and the Trash checks the entry after moving it into the Trash by descriptor.
3. Open, for M2 (Codex review of 96ea6be, P1, traced and not run): two loads of
   the same path share one remembered id. `Documents::decode` refreshes every
   loading claim with that path, and a pending read keyed by path replaces the
   earlier one.
   - Scenario: window A reads inode I, then another program renames I and puts J
     at the name before window B reads J.
   - Result: A's pending claim then remembers J, and I is unprotected until A's
     buffer registers.
   - Owed by M2: each load remembers its own read.
4. Open, for M2 (same review): a reload's newly read inode is unclaimed until
   adoption. Reloads skip the door lock (`fs.rs`), and the document's remembered
   id moves only at adoption.
   - Scenario: another program moves the file a reload just read and puts a new
     file at the name.
   - Result: the file read is unprotected until the reload completes, and A
     adopts that file's bytes.
   - Owed by M2: a reload claims the file it read until it completes.

   Both need another program to rename and replace the file in a sub-second window.
   The owner deferred them to M2, which owns external changes and reloads
   (VIEW-EXT-1), on 2026-11-17.

Accepted by the owner on 2026-11-18 (Codex review of d82a7e1..97c9b96):

5. Move to Recycle Bin moves first and checks after. Another program can swap the
   entry at the document's name, or the one that arrived in the Trash, between the
   move and its `fstatat` check. Outcome: every file ends either at its name or in
   the Trash; a swapped-in file found by the check is renamed back (`RENAME_EXCL`).
   A crash between the two leaves whatever was moved in the Trash.
6. That rollback can fail: the name was taken by then, or the volume is full
   (ENOSPC). The entry then stays in the Trash and the refusal names its Trash path
   (`NotPutBack`), never overwriting anything.
7. Save's writer on a volume without `RENAME_SWAP` (ENOTSUP, or one that ignores
   ownership) publishes with a checked `renameat`: an entry another program puts at
   the name between that check and the rename is replaced. The Trash, its rollback
   and restore have no such fallback: without `RENAME_EXCL` they refuse.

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
