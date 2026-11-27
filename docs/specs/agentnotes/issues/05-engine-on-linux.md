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
