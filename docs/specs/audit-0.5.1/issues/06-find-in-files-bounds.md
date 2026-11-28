# Find in Files: visit each folder once, bound each read

Status: resolved
Type: security fix
Owner: executor

`crates/tessera/src/find_in_files.rs` walks folders and follows linked folders with no visited
set, so a small tree of symlinks to its own folders makes n^k reads. Each walked file is read
whole with no size limit, unlike document open (`crates/tessera/src/fs.rs` `FILE_SIZE_MAX`,
`HUGE_UNAPPROVED_LIMIT`, `read_bound_at_most`).

Decision: keep a set of visited folder identities (device and inode, from the folder's own
metadata after following the link) for the walk and skip a folder already visited. Read each file
through the bounded reader with the limit document open uses without asking
(`HUGE_UNAPPROVED_LIMIT`); a larger file is skipped, and the result summary counts skipped
files the way it already reports unreadable ones (add the count if there is none). Cite what
Notepad++ does with linked folders and large files in Find in Files (`FindReplaceDlg.cpp`,
`Notepad_plus.cpp` `findInFolders`/`getMatchedFileNames`, tag v8.9.9 under
`.scratch/upstream/npp` in the main checkout) in the search chapter, and say where Tessera
differs. Tests: the walk (complexity above 5): a symlink loop and a diamond visit each folder
once.

## Answer

Deduplicated Find in Files folder traversal by opened folder `(dev, ino)` identity (`NodeIdentity`) and bounded followed disk reads and the closed-editor fallback to `HUGE_UNAPPROVED_LIMIT` via `Folder::read_followed_at_most` and `safe_save::read_bound_at_most`. Updated `docs/spec/04-search.md` with Notepad++ v8.9.9 citations.

Verified on host:
- `cargo test --locked --offline -p safe_save` (all passed)
- `cargo test --locked --offline -p tessera -- find_in_files::` (all passed, including symlink loop and diamond test)
- `cargo clippy --locked --offline -p safe_save -p tessera --all-targets -- -D warnings` passed
