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
- `TesseraFs::load` (Zed's settings, keymap, `.gitignore` and `.editorconfig` reads) uses the
  bound reader `load_bytes` uses, `safe_save::read_bound_at_most` (`O_NONBLOCK`, regular files
  only), capped at `npp_core::formats::MAX_FILE_BYTES`, then decodes UTF-8. A FIFO, a device or
  an oversized file is an error, never a hang; a link is followed, as Zed's own read did. It
  reads on Zed's background executor, as `RealFs::load` does: Zed awaits `load` on the UI
  thread (the settings observer's `.editorconfig` reads), and the test executor drives that
  executor's tasks, which a `smol::unblock` thread is outside of.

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
“Tessera doesn't let Zed change user files”. That first check reads only the path's
spelling; what keeps an operation inside is how it acts (Codex review of 79041cd, P1):
`safe_save::within` opens the root, walks to the entry's folder one name at a time with
`openat(O_DIRECTORY | O_NOFOLLOW)` (making missing folders with `mkdirat` where Zed's call
makes them), and acts relative to that folder's descriptor: `mkdirat`, `symlinkat`,
`openat(O_CREAT | O_NOFOLLOW)`, `unlinkat` (a recursive removal lists and unlinks through
descriptors, never following a link), `renameat` or `renameatx_np` with `RENAME_EXCL`, and
raw writes through the bound writer in that folder (`Within::write`). No path is handed to
`RealFs` or looked up again after the walk, so an internal symlink, a `..`, or a folder
another program swaps for a link after the check fails the walk (ENOTDIR or ELOOP) instead of
leading outside (`raw_mutations_act_through_what_they_checked`). A link at a raw write's final
name is refused, not followed. What cannot act through a descriptor is refused after the
checks: `Fs::trash` and its restore (the system Trash call takes a path), and `git_init`,
`git_clone` and `git_config` (a `git` subprocess takes a path). Within the two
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
| Tessera `fs.rs` | All raw Fs entry points; `seams.rs` delegates in tests | One internal-root boundary; user mutations return errors. Each allowed mutation acts through the folder descriptor it walked from its root (`safe_save::within`); raw `trash`, its restore, and git init/clone/config are refused, since they act only by path. |
| `project/buffer_store.rs:389-455`, `worktree/worktree.rs:1845-1917` | Save, Save As, Save All, close/quit save | BufferWriter bypasses raw Fs; preserved through safe_save. |
| `worktree/worktree.rs:1778-1805,1921-1970`, vendored `project/worktree_store.rs:630-706` | Project create, copy, rename, delete, trash | User paths refused; trash refused everywhere. Project panel is not linked or initialized by Tessera; no performed Notepad++ command uses these paths. |
| `workspace/workspace.rs:11646-11665` | Create/open Zed configuration files | Tessera's config/keymap paths are below its data root; allowed. Arbitrary user destinations refused. |
| `settings/settings_store.rs:591-597` | Settings atomic writes | Global config below Tessera data root allowed; local project settings outside it refused. Static key bindings are loaded by Tessera. `settings_file.rs:82` creates a symlink only in a test. |
| vendored `project/lsp_store.rs:3829-3938` | LSP workspace edits: create, rename, delete | User raw operations refused. Text buffer edits still save through BufferWriter. Tessera trusts no folder, disables LSP, and performs no Notepad++ LSP file operation. |
| vendored `project/git_store.rs:9576`, `:3227-3296`; `git_ui/src/clone.rs:42` | Remove a Git worktree; Git panel init, clone, config | User paths refused; init, clone and config refused everywhere; no performed Notepad++ Git command. Repository Git subprocess operations do not use Fs and are not made safe by this boundary. |
| `search/project_search.rs:838`, `:6507` | Search / Replace in Files | Search reads only; replacement edits buffers and saves through BufferWriter. `remove_file` at 6507 is a test. No raw user mutation required. |
| vendored `project/prettier_store.rs:922-941` | Formatter installation/config | Internal roots allowed; external paths refused. Node runtime unavailable; formatter downloading off. |
| vendored `project/agent_registry_store.rs:372-538`, `agent_server_store.rs:1104-1412` | Agent caches/installations | Internal roots allowed; network blocked, these services not initialized. Tessera AI uses pi RPC instead. |
| `dap/adapters.rs:290`, vendored `project/debugger/dap_store.rs:217` | Debug adapter cache cleanup/install | Internal roots allowed; debugger not initialized by Tessera. |
| `extension/extension_builder.rs:107`, `extension_resources.rs:10-101` | Extension build/copy resources | Internal roots allowed. Extension host and dev_container are not in Tessera's linked graph. Their archive/download callers cannot execute here. |
| `fs/fs.rs:3619-3630` | Recursive copy helper | Every recursive mutation re-enters Fs and the boundary. |
| Tessera `menus.rs`, `docs/spec/command-coverage.md` | File > Rename, Move to Recycle Bin, Save a Copy As | All three were already **missing/disabled** at d930af6; none had an Fs caller to migrate. This fix does not silently disable a performed feature. |
| Tessera `fs.rs` `save_copy` (Documents `copy_of`, `Door::write_copy`) | File > Save a Copy As (`NppCommands.cpp:452-454`, `NppIO.cpp:2048-2055`, `Buffer.cpp:1706-1710`) | A Documents operation, not raw Fs: the buffer is encoded as Save encodes it and written through safe_save under the door lock. The destination is bound once, in the turn its panel returns, as Save As's approval is (`Documents::copy_of`, `Copy::approved`; a name copied to before may name another file by now, Codex on d82a7e1, P2): no file in that folder, which the write then creates exclusively (`RENAME_EXCL`), or the file the user agreed to replace, which the write refuses unless the entry still holds it. The background worker never samples the destination for authority (Codex review of 79041cd, P1). That one binding decides everything; a path never decides who owns a file (Codex on d82a7e1, P1). It is the document's own file only when it is the entry the document is bound to, by its own binding: every document keeps the binding of its own last read or write (`Document::binding`, keyed by its buffer), so another window's read of the same path never rebinds it (Codex on 97c9b96, P1): the same folder, inode and final name, or that name found deleted in that folder (`is_entry`). Otherwise the claims are checked against its inode (`Documents::copy_claimant`) and any other document's claim refuses it (Save As's rule); its own file is allowed through any name, a link included. `write_atomically` writes to that binding, so a link put at the name after the check is a change K1 refuses (Codex on 5b3d6b3, P1). Written over its own file, the document's binding and remembered id move to the file written, so its next Save and a later copy through the same link meet the new inode (Codex on 5b3d6b3 and d82a7e1, P2). Tessera's own write rebinds the document that wrote it: a Save, and a Copy onto its own file, each with the document's queued plain Saves chained onto the file written (Chaining below; Codex review of 79041cd, P3, `a_copy_onto_its_own_file_chains_its_queued_save`). Another document bound to the entry it replaced (one file open in two windows) keeps the binding of its own read, since its text never showed the bytes written, and its Save is refused until it reads the new file, as Zed reloads a clean buffer (the one rule; `one_file_in_two_windows_saves_from_each`). A read never rebinds another document either. Raw `Fs` writes keep their own path map in the door, which no document consults. The source's path, unsaved state, format and title do not change; no claim is taken. |
| Tessera `fs.rs` `trash` (Documents `sole_claimant`, `Door::trash`) | File > Move to Recycle Bin (`NppIO.cpp:2346-2380`, `Buffer.cpp:1185-1208`) | A Documents operation, not raw Fs, and no trash-rs: under the door lock, only when the document is the file's sole claimant, `safe_save::trash_bound` works through descriptors and never looks a path up after its check (Codex on d82a7e1, P1). It opens the entry's folder (`O_NOFOLLOW_ANY`) and checks the entry there without following: a regular file must be the bound file in the bound folder; a link must lead to the bound file, and the link is what goes (a link's target is fixed for its inode, so a relative link is never resolved again from the Trash; Codex on d82a7e1, P2). It opens the Trash of the file's volume by descriptor (`~/.Trash` opened `O_NOFOLLOW` from the home folder's `O_NOFOLLOW_ANY` descriptor, or `<f_mntonname>/.Trashes/<uid>` created 0700; a folder this user owns on that volume; otherwise refused, never a path-based fallback; Codex on 97c9b96, P2), renames the entry there with `renameatx_np` `RENAME_EXCL` under the first free Finder-style name ("a 2.txt", the stem cut at a UTF-8 boundary to fit `NAME_MAX`; Codex on 97c9b96, P3), and checks what arrived by `fstatat` without following against the entry checked. A mismatch is renamed back (`RENAME_EXCL`) and refused; if the name was taken by then, it stays in the Trash and the error names it (`NotPutBack`). No private folder exists at any step, so a crash leaves the file at its name or in the Trash (Codex on d82a7e1, P2). A volume without `RENAME_EXCL` (ENOTSUP) is refused with "its volume cannot move it without risking another file there", and so are its rollback and restore: no plain-rename fallback (Codex on 97c9b96, P1). The document (its own binding and claim) is dropped only after the move, and its tabs close in every window without asking. The door gives its own `TrashId` (a version range Zed's `RealFs` slotmap never reaches), recording the moved entry's identity and the identity of the folder it left; `Fs::restore` checks both by descriptor (ESTALE refuses) and puts it back with `RENAME_EXCL`, refused while a document claims the path (Codex on 97c9b96, P2). Limits 5 and 6 below are accepted. Finder's Put Back has no record of where the file came from (Tessera writes no `.DS_Store`). File > Rename is a Documents operation too (`Door::rename`, `safe_save::rename_bound`; 03-editing VIEW-RENAME-1). In test builds the door trashes into `tessera-test-Trash` in the temporary folder (`safe_save::trash_bound_into`), never the user's Trash; `TrashRestorer` and the one-rule checker fail any run whose move reached `~/.Trash` (guard: `a_test_trash_never_reaches_the_users_trash`). |
| Tessera `find_in_files.rs` `replace_on_disk` (`fs.rs` `FilesDoor::write`) | Search > Replace in Files on files no document shows (`Notepad_plus.cpp:2069-2180`, SRCH-FIF-1) | A door operation, not raw Fs: each file is read and written by name through the folder descriptor the walk opened (`safe_save::Folder`), against the binding of its own read; under the door lock, a file anyone claims (an open or loading document, a Save As not adopted yet, a reload not ended; `Documents::claimant` with no asker) is left alone and named as skipped (`a_file_claimed_after_the_walk_is_not_written`). An open document is replaced in its buffer and saved through BufferWriter. |

No performed Notepad++ feature was found that requires an unrouteable raw user
mutation. Save a Copy As and Move to Recycle Bin are explicit Documents operations
under the save door (rows above); Rename is one too, with claim
updates (VIEW-RENAME-1). Enabling a Zed raw command is not an implementation of those features.

### Ownership lifetime

BufferWriter returns `(File, opaque guard)`; Zed holds the guard through
`file_updated` and `did_save`. Dropping it at any point releases only its save id,
including after a successful writer tail. A load likewise has a unique id and
blocks every writer until it registers or ends. File identity (`safe_save::FileId`)
uses the nearest resolvable ancestor when a parent was deleted, NFC normalization,
and the volume's case-sensitivity probe.

### Claims and the one rule (owner decisions, 2026-11-16 and 2026-11-17)

Two checks guard every write, both under the door lock: the one rule decides what a
document's own save may replace, and claims decide which files anyone's write may touch.

**The one rule.** A write lands on a path only if the file at that path, when the write
happens, is the exact file the writing document's bytes are based on. "The exact file" is
identity: device and inode (`FileId::same_file`, and safe_save's K1 binding, checked by
the bound writer at the write itself). A name, a folded name or a path never stands in
for it. K1's other checks stay: the folder, the final name byte for byte, and the
permissions it recreates a deleted file with (K9).

- **Base.** It is frozen with the bytes, in `Documents::begin_save` (`Ticket::base`). For
  a Save it is the document's binding: the file the document last read and took (its
  open, or a reload Zed applied) or last wrote itself, whichever the door stamped later.
  For a Save As it is what the user approved: the destination taken in the panel's own
  turn, before Zed's worktree lookup awaits (`Documents::approve`): no file in that
  folder, or the file the user chose to replace. `begin_save` refuses a Save As whose
  destination is no longer that entry (`Refusal::Unapproved`), and the writer refuses
  one that changes after. A Save As never recreates a destination deleted after its
  panel; only a Save of the document's own file recreates it (K9). When the folder did
  not exist at the panel, the approval holds the nearest existing folder above by
  identity, and the door makes each missing folder itself (`Unmade::make`): `mkdirat`
  relative to the descriptor of the folder above, then `openat(O_DIRECTORY | O_NOFOLLOW)`
  from it, and the write is approved for that descriptor's identity, never a sample by path
  (Codex review of 79041cd, P2; `unmade_folders_are_approved_by_what_made_them`). It writes
  only into the folder it made: a folder or a link put there meanwhile is refused, never
  followed. A Save As onto a file another document has open is still refused by the
  claims below.
- **Chaining.** When a save of document D lands, every queued plain Save of D based on
  the entry it replaced at that path (folder, final name and file) moves onto the file it
  wrote (`Document::queued`, `Documents::landed`). Two queued Saves of one document then
  land in turn and never refuse each other. A queued Save As never moves: it stays at what
  its panel approved, so one queued behind a write that replaced that file is refused
  (Codex review of 79041cd, P2; `chaining_never_moves_a_queued_save_as`). A hard link of the same file under another
  name is another entry, so a chain never moves a save onto it. Another document's write
  is never chained: a twin bound to the file D replaced is refused until it reads the new
  one.
- **Reads wait for their load.** A read a load may build a buffer from stays until a
  buffer adopts it or every load of its path ends; it is never evicted. Reads no load
  waits for (project search's) are not kept. Past 64 waiting reads a new load's read is
  refused with an error that says to open the file again.
- **Unbound.** A document whose base is unknown has no binding, and its Save is refused
  with `Refusal::Unbound`, which says Save As still works. That covers ambiguous reads
  and a rename Zed reports (`file_changed`) whose new name is another file than the bound
  one. Save As to a new path works.
- **Ambiguous reads bind nothing.** The door's `open_sync` and `load_bytes` receive a
  path, not a buffer, so Tessera cannot know which twin asked, and the vendored `project`
  is not patched to say. A reload read may still be filed for every document on the
  path. A buffer adopts a read's identity only when every read it could have been built
  from (same path, same text) is of one entry: one folder, final name and file. Two hard
  links of one file are two entries, so two loads of one link that read two of them contest
  each other and neither adopts the other's name (Codex review of 79041cd, P2;
  `overlapping_loads_never_adopt_another_entry`). Reads of two files that decode to one text
  (I in UTF-8, J in UTF-16) mark each other contested. Whoever adopts either is unbound,
  and a twin keeps its copy of a contested reload read, so it is unbound too. One read of
  one file adopted by both windows binds both (`one_file_in_two_windows_reloads_into_both`).

The rule replaced the special cases of four review rounds, which are deleted: the
adopted-reload counter, `save_binding`'s path-equality branches, read deduplication by
path and text, and the folded-place match of `FileId::is` where it decided a write
(following a rename; the asker's own-file exemption in `State::claimant` only lets a write
past the claims to the one rule, which decides it). The
vendored `Buffer::is_reloading` stays: reload records are filed for every document on a
path, and when a reload ends only documents with a reload in flight keep theirs (Codex
review of 23369d5, finding 4).

The checker is `crates/tessera/src/one_rule_checker.rs`. It enumerates every interleaving
of 30 scenarios (1176 orderings: fourteen first-round scenarios, 1009; eight from the Codex
review of e49ba0b, 128; and eight of Save a Copy As and Move to Recycle Bin from the Codex
review of 79041cd, 39, in `copy_and_trash_keep_the_one_rule`). It drives the real `Documents`, `TesseraFs`'s door
and safe_save, with Zed's own `Buffer::reload`, in a fresh temporary folder per ordering.
A Save As starts at its panel's return; each write is two steps, its decision and its
landing, with only another program acting between them; that program replaces, rewrites,
renames, hard-links, re-points a symbolic link to, or deletes a file, swaps a link in for
a folder, and project search can push reads through the queue. A model kept apart from
the product judges each step:

- a landed write replaced its ticket's base entry, its own chained write, or what the Save
  As panel approved;
- a refused write changes nothing;
- each document's binding is exactly the entry its own latest adopted read or landed write
  produced, never one it saw earlier;
- a landed copy replaced what its panel approved; onto its document's own entry it moves that
  document's binding and queued plain Saves onto the file written, and no other document's;
- a Move to Recycle Bin that succeeds took away exactly the entry at the document's name that
  is the file it is bound to, and nothing else.

The copy and Trash scenarios were shown to catch a broken rule: with the copy's worker
sampling its destination again, the copy's own-file chaining removed, and the Trash taking
whatever is at the name, five of the eight scenarios failed.

Case-only scenarios run only where the volume ignores case, and the test prints which it
skips. At 2521491 four scenarios failed: the queued Save after a Save As, both case-only
renames, and the equal-text reloads.

**Claims.** Every claim (an open or loading document's name, a Save As not adopted yet,
a reload read and not yet adopted or ended) also remembers the file its name stood for
when Tessera last read or wrote it: a `FileId` from the bound read itself
(`FileId::bound`), taken after each write through the door and at adoption, `None` if
the name did not resolve then. Under the door lock, a write is refused if its target is
any of these:

- (a) the file an open or loading document's name resolves to now;
- (b) the file that name resolved to when Tessera last read or wrote it (the remembered
  place);
- (c) a folder that holds (a) or (b);
- (d) the literal name itself.

A target that cannot be resolved is refused to everyone, its owner included. A document
writes its own file even while another document claims it too (one file open in two
windows), but only through (a) or (d): its name, literally or resolved now. A match
only through its remembered id never exempts it, since the file system reuses inodes
(`m1i_a_reused_inode_grants_no_ownership`). A remembered id matches by place, or by
inode while that inode still exists (`FileId::is`). A folded name may serve a claim,
because a claim names files; passing the claims never decides a write, the one rule does. Each load of a path keeps
every file read there while it loads (a claim too many is safe, a lost one is not;
`two_loads_keep_their_own_reads`). Tessera does not follow dangling links to guess where
a name would lead.

Guaranteed: another program that replaces a file between Tessera's read, or the Save As
panel, and the write, by an atomic save, a rename, a hard link, a re-pointed symbolic link
or a delete and create, gives the entry another file or none, and the save is refused
(`a_queued_save_does_not_borrow_a_later_reload`,
`a_rename_does_not_bind_an_unread_replacement`, and the checker's
`every_ordering_after_the_panel_keeps_the_one_rule`).
A name another program redirects after Tessera's read to a file Tessera then writes for
another document leaves the first document's next save refused, because its base is not
the file there.

Limits:

1. **A rewrite in place.** Another program that rewrites a file in place keeps its inode,
   so identity cannot see it, and the save overwrites that program's bytes. Ticket 5's
   modification-time check owns this limit. The checker counts such writes and passes
   them.
2. **The window before `renameat` without `RENAME_SWAP`.** The bound writer resolves the
   path once and opens the folder with `O_NOFOLLOW_ANY`, so a link changed after
   resolution fails the write. It checks the entry by descriptor, then swaps with
   `RENAME_SWAP` and verifies the entry it swapped out, undoing the swap if that is not
   the bound file. On a volume without `RENAME_SWAP`, safe_save checks once more and then
   calls `renameat`, and a file another program swaps in between those two calls is
   replaced (limit 7). The door lock serializes only Tessera's own operations. Save a Copy
   As and Move to Recycle Bin add no window of their own: a copy writes only through the
   binding it checked, and the Trash checks the entry after moving it into the Trash by
   descriptor (limit 5). The folders a Save As makes are made relative to their parent's
   descriptor and opened from it without following, so a link is never followed and a
   folder swapped in after a folder's open is refused. No call makes a folder and returns its
   descriptor, so a real folder another program swaps in between one folder's `mkdirat` and
   its `openat` is the one opened and approved.
3. **Inode reuse.** Identity is device and inode. A file deleted and another created
   that the file system gives the same inode (and, for an entry, the same folder and
   name) is the same file to every check here.
4. Closed by M2: two loads of one path sharing one remembered id (Codex review of 96ea6be,
   P1), and a reload's newly read file unclaimed until adoption. Each load keeps every file
   read there while it loads (`two_loads_keep_their_own_reads`), and a reload's read is a
   claim of its document until the buffer adopts it or the reload ends (Claims above).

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
   On Linux (Agents Notes, 2026-11-27), FAT, exFAT, NTFS, FUSE and SMB/CIFS volumes count as
   ignoring ownership and take this path, so on them the exchange and `RENAME_EXCL` are never
   tried. FUSE is in the list because its server, not the kernel, decides who may open a file,
   unless the mount sets `default_permissions`. The strongest alternative, rejected for now: read
   `default_permissions` and `allow_other` from `/proc/self/mountinfo` and treat a FUSE volume
   with both as owned, or keep trying `RENAME_EXCL` on these volumes. Revisit if the vault's sync
   folder is a FUSE or SMB mount (rclone, sshfs, a NAS share), where this becomes every save's
   path (issue 05, Sol U5 F3).

- **O1, O2:** on Linux, a save or copy reads the source's mode and its access ACL in separate
  calls, and checks them again in separate calls (`sys::still_holds`). The file's owner or root
  can change its permissions two or three times during one save, so that the staged file gets a
  mode from one state and the ACL, or no ACL, from another. The new file can then grant a
  reader access that no single state of the source gave. `sys::agrees` refuses a copied ACL whose
  bits differ from the mode used (ac9e3bec). A race that copies no ACL still passes. Accepted by
  the maintainer, 2026-11-27, after three fixes (issue 05, F1). The strongest alternative, not taken: a
  ctime fence across the reads, whose cost in refused autosaves is unmeasured. macOS has the same
  shape and is accepted with it.

Recorded under the owner's 2026-11-19 rule, "one more Codex pass, then any further P1 in
these classes is a limit" (Codex review of de75af6..75d5330). Raw mutations reach only the
Tessera data folder and the system temp folder; no enabled Tessera action reaches these
paths, and user folders stay refused.

8. `safe_save::within` canonicalizes the configured root again on each mutation
   (`within.rs` `rooted`). A program that replaces the root folder itself with a link
   between Tessera's boundary check and the walk redirects that one raw mutation to the
   link's target. The roots' parents are the user's own Library and temp folders.
9. Raw copy reads its source through the bounded reader with a no-follow final component.
   `within.rs` `copy_into` opens an existing destination with `O_TRUNC`.
   `O_NOFOLLOW` stops a symbolic link but not a hard link, so a hard link placed inside
   a root to a file outside it is truncated and rewritten in place.
10. The claim check resolves links before applying `..`, while the walk drops `..`
    lexically. A path with `..` after a link can be checked as one entry and changed as
    another entry inside the same root.

Known hardenings, not taken under that rule: hold each root's descriptor from startup
instead of resolving it per call (8), refuse a destination with more than one link or
write it by rename (9), and refuse `..` in raw paths (10).

Caller note: `Documents::claimant` (the door's writes, raw mutations, `begin_save`)
and `open_elsewhere` (Save As's "The file is already opened.") apply the same
claims. A new operation that changes a user file takes a claim the same way: a
remembered `FileId` taken under the door lock when it reads or writes.

Archive extraction remains refused even inside the allowed roots: a streaming unpack
can encounter a document opened after the initial check, and individual entries do
not re-enter Fs. Thus confinement does not subsume that special case. There is no
linked/initialized archive caller in Tessera, so retaining it breaks no performed
feature. No tests were deleted; the existing raw-directory test now expects the
shared boundary to refuse even an idempotent create of a claimed folder.
