# 05 Engine crates on Linux

Status: open
Type: task
Owner: Claude main session
Blocked by: 01

The work, its pass conditions and its verification are U5 in
[plan.md](../plan.md) ("### U5. Engine crates on Linux").

## Comments

### 2026-11-27: engine crates pass on Linux (Claude main session)

Commits on `feat/agentnotes`: c465b08a to f4b904a8.

**Verified**

- `safe_save`: 108 tests on omarchy (btrfs, kernel 7.2), 116 on the Mac; clippy `-D warnings`
  clean on both. K7.2 (`k7_2_a_link_put_in_the_resolved_path_before_the_folder_is_opened_is_not_followed`)
  plants a link at an ancestor after resolution, and `openat2` with `RESOLVE_NO_SYMLINKS` refuses
  it. Every Linux save swaps with `renameat2(RENAME_EXCHANGE)` on btrfs.
- `npp_core`, `npp_regex`, `uchardet`: 644 tests on omarchy with `--test-threads=1`; clippy clean.
  The Mac suites pass.
- The vendored C++ builds under GCC 16.2.1 and clang++ with libstdc++. Three Boost config headers
  were added byte for byte from v8.9.9 (ADR 0013). Both `build.rs` files pass `-include cstdint`,
  so no vendored file is patched for Linux (ADR 0013, ADR 0014).

**Decisions**

- `-include cstdint` over a per-file patch: `ScintillaTypes.h` and `nsCharSetProber.cpp` use
  `intptr_t`/`uintptr_t` without including `<cstdint>`, which libc++ and MSVC reach transitively
  and libstdc++ does not. One flag keeps every vendored byte Notepad++'s.
- Linux `O_SEARCH` is `O_RDONLY | O_DIRECTORY`. macOS's is `O_EXEC | O_DIRECTORY`; a probe on both
  systems gives the same errno for a file, a link to a folder and a link to a file, with and
  without `O_NOFOLLOW`. No test was added: every affected caller scores 0-3 on `cccc`
  (`AGENTS.md` asks for more than 5).

**Residuals on Linux** (none blocks U7)

- A save gives the file a new birth time: Linux reads `statx`'s but has no call that sets it.
- A folder this user may search but not read cannot be opened. `O_PATH` would allow it, but
  `O_PATH` descriptors refuse `fsync`, xattr and `fchmod` calls (EBADF), so every use of the
  folder descriptor would need checking first.
- The folder is not fsynced after the swap: the staged file is fsynced, the rename is not made
  durable. After a power cut a save can roll back to the previous version; it never tears. The
  macOS writer does not fsync the folder either. Revisit when U7 applies changesets.
- ext4 and f2fs per-folder case folding is not detected (`ignores_case` checks FAT and exFAT).
- File attribute flags (`chattr`: immutable, no-dump and the rest) are not kept; Linux has no
  `st_flags`.
- macOS only: the `settings` module and `trash_bound` (the system Trash). On Linux a caller names
  its folder through `trash_bound_into`; the freedesktop Trash needs an info file per entry.
- `openat2` is required. A kernel before 5.6, or a seccomp filter that blocks it (some container
  runtimes), makes the save fail with that errno; there is no fallback, by choice (KTD3).
- `renameat2` EINVAL or ENOSYS with a flag reads as ENOTSUP, so a volume without the exchange takes
  macOS's no-swap path. EINVAL also covers bad arguments, which then read as "no exchange here".
- In a folder with a default ACL, a new file gets `0666 & !umask` and no ACL, as hardening K2
  drops inherited entries. A plain Linux create would apply the default ACL and skip the umask.
- Load-sensitive tests on omarchy's i7-2620M (4 threads): in a parallel run,
  `adjacent_`/`overlapping_replacements_compose_in_linear_time` (1 s budget) took 1.9 s and 2.2 s,
  `a_growing_stall_run_ends` and `random_searches_never_panic` hit the 20 s `ends` timeout, and
  `garbage_and_huge_sessions_do_not_panic` took 30.5 s (budget 30 s). Alone they take 0.6 s, 7.5 s,
  8.0 s and 13.3 s, and the serial run passes. The Mac showed the same three search tests failing
  at load average 125-200 and passing alone. Linux gates for these crates run with
  `--test-threads=1`.

### 2026-11-27: Sol's adversarial review of the Linux backend (Claude main session)

Sol at high (`codex-auto exec -s read-only`) reviewed c465b08a..f4b904a8 and raised 11 findings.
Fixes are in 30b3d822.

**Fixed, each with a test that failed without the fix on omarchy**

- F1 (High): the published mode came from the stat taken before the ACL was read. An ACL put on
  the original in between carried its own mask, and the save published the older group bits over
  it, so a masked-out `nobody` entry became effective. `sys::copy_acl` now returns the bits the
  ACL itself carries (Linux), and `keep_permissions` uses them. Test
  `an_acl_put_on_the_original_while_staging_keeps_its_own_mask`: before the fix, mode 0o640 where
  0o600 was expected.
- F5 (Medium): a new file in a setgid folder took the user's primary group, because the staging
  directory's `fchmod(0o700)` dropped the inherited setgid bit. The directory now keeps the bit,
  and is chmodded only when its mode is wrong. Test
  `a_new_file_in_a_setgid_folder_takes_the_folders_group`: before the fix, gid 1000 where 967
  was expected. It skips when the user has no supplementary group.
- F10 (Low): K10 counted ACL entries, so a deny turned into a grant still passed. On Linux it now
  compares the entry itself. With the setup mutated to grant `nobody` read, K10 fails:
  `[(2, 4, 65534)]` against `[(2, 0, 65534)]`.

**Verified at 30b3d822**

- omarchy: `cargo test --locked -p safe_save -- --test-threads=1`, 110 passed; clippy
  `--all-targets -D warnings` clean.
- Mac: `cargo test --locked -p safe_save`, 116 passed; clippy clean. The three new tests are
  Linux-only; the macOS `copy_acl` returns no bits, as an extended ACL carries none.

**Recorded, not fixed**

- F3 (High): on volumes counted as ignoring ownership (FAT, exFAT, NTFS, FUSE, SMB/CIFS) the
  exchange and `RENAME_EXCL` are never tried, so every save there takes the checked `renameat`
  with its window. This is shared code, also on macOS, pinned by K7.2/N4. The FUSE
  classification and its alternative are in ADR 0018, item 7.
- F6 (Medium): the writable-folder check `faccessat(folder, name, W_OK, 0)` follows a link at
  the name. It predates the Linux work and is the same on macOS. A link swapped in at the name
  can make a read-only file pass that check (or a writable one fail it); the bytes still go
  through the bound swap, which checks the opened file's identity. Outside U5.
- F2: on SMB/CIFS the server applies its own inherited ACL to the renamed file; the original's
  is not kept.
- F4: on SMB/CIFS the Linux client may unlink the destination and retry the rename. If the retry
  fails, the original is gone, and the stage cleanup then removes the staged copy: neither
  version is left on disk. The editor still holds the text. Applies only to the checked path.
- F7: SELinux labels (`security.*`) are not copied; `copy_xattrs` copies `user.*` only. Neither
  target machine enforces SELinux.
- F8: ext4 and f2fs case folding is not detected (already listed above).
- F9: on OverlayFS a save that copies up the file changes its identity, so the bound check
  refuses the save rather than writing blind.
- F11: `chattr` flags, no-dump included, are not kept (already listed above).
- `renameat2` ENOSYS from a seccomp filter reads as "no exchange here" and takes the checked
  path, rather than failing.

F2, F3 and F4 all sit on the checked-rename path. That path becomes every save's path if the
vault's sync folder is a FUSE or SMB mount (rclone, sshfs, a NAS share); on btrfs, ext4 and APFS
it is not reached. The choice of sync provider decides whether they need work.
