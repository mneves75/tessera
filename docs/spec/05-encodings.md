# 05 — Encodings, EOL, load and save (M1)

Sources are at tag `v8.9.9`. Fixture ids refer to [14-conformance.md](14-conformance.md); every
behavior below is **unverified** until its fixture exists.

## Encoding model

Notepad++ tracks two things per buffer (`Buffer.h`): a `UniMode` and an integer code page
`encoding` (`-1` = none).

| UniMode | Meaning | BOM written |
|---|---|---|
| `uni8Bit` | "ANSI": bytes in the system code page | no |
| `uni7Bit` | pure ASCII; resolved to `uni8Bit` or `uniUTF8_NoBOM` after load (`Buffer.cpp:1159–1175`) | no |
| `uniUTF8` | UTF-8 with BOM | EF BB BF |
| `uniUTF8_NoBOM` | UTF-8 | no |
| `uni16BE`, `uni16LE` | UTF-16 with BOM | FE FF / FF FE |
| `uni16BE_NoBOM`, `uni16LE_NoBOM` | UTF-16 without BOM | no |

- `encoding != -1` (a code page chosen from Encoding > Character sets, or detected): bytes are
  converted **to UTF-8** on load (`Buffer.cpp:2292–2298`) and back to that code page on save
  (`FileManager::saveBuffer`, `Buffer.cpp:1623–1638`; snapshot payloads `1380`, elevated save
  `1463`).
- `encoding == -1` and Unicode modes: `Utf8_16_Read::convert` turns UTF-16 into UTF-8.

## macOS code page model (ENC-SYS-1)

Tessera runs Notepad++'s branches for a Windows system whose code page is UTF-8 ("Beta: Use
Unicode UTF-8 for worldwide language support"), [ADR 0006](../adr/0006-utf8-system-code-page.md):

- The system code page is 65001. **Every Scintilla document is UTF-8** and Scintilla's code page is
  always `SC_CP_UTF8`.
- A file with no BOM, not UTF-16, not valid UTF-8 and no detected code page is converted to UTF-8
  from the *default code page*, and the buffer keeps that code page (`Buffer.cpp:2309–2340`).
- Pure ASCII gets code page 65001, which `resolveLoadedEncoding` turns into `uniUTF8_NoBOM` with no
  code page (`Buffer.cpp:2321–2322`, `1159–1175`). An empty file is UTF-8 (`Buffer.cpp:2205`).
- *Encode in ANSI* and *Convert to ANSI* use this Mac's ANSI code page (CFG-DEV-7 below), where
  Notepad++ on a UTF-8 system disables them (`Notepad_plus.cpp:726–731`, `NppCommands.cpp:3002-3005`).
- A new-document default of ANSI becomes UTF-8 with BOM, and "Apply to opened ANSI files" is off
  (`Parameters.cpp:6553–6571`).

The *default code page* is `defaultCodepage()` (`Parameters.h:1706–1715`): Windows returns the
system locale's ANSI code page. Tessera loads with 1252 whatever this Mac's language
(`crates/tessera/src/documents.rs`, `DEFAULT_CODE_PAGE`), so a file reads the same on every Mac.

**CFG-DEV-7 — ANSI is this Mac's Windows code page** (main-session decision, 2026-11-19). On a
UTF-8 system Notepad++ has no ANSI code page, so *Encode in ANSI* returns at once
(`NppCommands.cpp:3002-3005`) and both ANSI items are disabled (`Notepad_plus.cpp:726–731`).
Tessera performs them with the code page Windows gives the system locale of the first macOS
preferred language (`NSLocale.preferredLanguages`; `npp_core::codepage::ansi_for_language`, table
below):

- *Encode in ANSI* (`IDM_FORMAT_ANSI`) is *Character sets* with that code page (ENC-MENU-1): the
  same prompts, then the file read again in it; an untitled document just takes the code page.
  Notepad++ without a code page only switches Scintilla's mode (`3091-3098`); Tessera's text is
  Unicode, so the bytes are read again instead.
- *Convert to ANSI* (`IDM_FORMAT_CONV2_ANSI`) does nothing on a document that has a code page
  (`NppCommands.cpp:3216-3221`); otherwise the text is kept and written in that code page from
  then on, an unsaved change with undo emptied (`3226-3229`, `3421-3424`), the path every
  *Convert to* takes. A character the code page lacks takes its best fit or `?` on save, and the
  save warns first (MAC-SAVE-1).
- Tests: `ansi_code_page_follows_the_language`, `ansi_is_this_macs_code_page`.

| Code page | Languages |
|---|---|
| 1250 | cs, hu, pl, ro, hr, sk, sl, sq, bs, sr-Latn |
| 1251 | ru, uk, be, bg, mk, sr-Cyrl, kk, ky, tt, mn |
| 1253 | el |
| 1254 | tr, az |
| 1255 | he |
| 1256 | ar, fa, ur |
| 1257 | et, lv, lt |
| 1258 | vi |
| 874 | th |
| 932 | ja |
| 936 | zh-Hans |
| 949 | ko |
| 950 | zh-Hant |
| 1252 | every other language |

Fixtures run the reference profiles with the UTF-8 option on: en-US and pt-BR (1252), ja-JP (932).

## Load: decision order (ENC-LOAD-1)

On the first 128 KiB block (`blockSize = 128*1024 + 4`, `Buffer.cpp:56`):

1. **BOM** (`Utf8_16_Read::determineEncodingFromBOM`, `Utf8_16.cpp:275`): FE FF → UTF-16 BE,
   FF FE → UTF-16 LE, EF BB BF → UTF-8. A BOM clears any code page (`encoding = -1`).
2. Else, if the encoding is still unknown and *Preferences > MISC > Autodetect character encoding*
   is on: **uchardet** over that first block (`FileManager::detectCodepage`, `Buffer.cpp:1934`);
   the charset name maps to a code page via `EncodingMapper`. A **TIS-620** answer is ignored
   (uchardet confuses UTF-8 with it).
3. Else `Utf8_16_Read::determineEncoding` (`Utf8_16.cpp:222`): UTF-16 LE without BOM when the length
   is even, byte 0 ≠ 0, byte 1 = 0 and Windows `IsTextUnicode(IS_TEXT_UNICODE_STATISTICS)` agrees;
   otherwise `utf8_7bits_8bits()` (`Utf8_16.cpp:45`): any NUL → not UTF-8; valid UTF-8 sequences of
   2–4 bytes → `uniUTF8_NoBOM`; only ASCII → `uni7Bit`; anything else → `uni8Bit`, then ENC-SYS-1.
   UTF-16 BE without BOM is never detected.
4. HTML/XML files: a declared `encoding="…"` or `<meta charset>` is applied before loading
   (`NppIO.cpp:443`, `Notepad_plus.cpp:1188`). M2.

Later blocks are converted with the same decision; a multibyte character split across blocks is
carried into the next block (`incompleteMultibyteChar`, up to 8 bytes). Exception ENC-EX-1 covers the
end of the file.

macOS adaptation: `IsTextUnicode` does not exist. ENC-LOAD-2: NppCore ports Wine 10.0's
`RtlIsTextUnicode` statistics test (`dlls/ntdll/rtlstr.c`). That proves Wine fidelity, not Windows
equivalence; fixtures from the reference build decide.

Edge cases with fixtures: empty file; one byte; file ending mid-sequence (UTF-8 and DBCS); NUL inside
otherwise valid UTF-8; UTF-16 LE odd length; a 128 KiB boundary inside a 4-byte UTF-8 character, a
UTF-16 surrogate pair and a DBCS character; a file of 200 MB (large-file mode, no styling).

ENC-LOAD-3: `<GUIConfig name="DetectEncoding">` (`Parameters.cpp:6231-6235`; `yes`, `no`, else
`yes`) is Preferences > MISC > Autodetect character encoding. With `no`, a document's load skips
uchardet (`Buffer.cpp:2258-2262`, `_detectEncoding`): a file with no BOM and no stored code page
is read as UTF-8 or ANSI only. A reload already starts from the document's code page
(ENC-RELOAD-1), and Encoding > Character sets turns uchardet off whatever the switch says. Find in
Files (T2's `find_in_files.rs`) still detects; it reads through `documents::load_options`, which
has no app to read the switch from. Test: `detect_encoding_no_skips_uchardet`.

## EOL (ENC-EOL-1)

`getEOLFormatForm` (`Buffer.cpp:69`): the **first** line break in the file decides: CR LF →
Windows, lone CR → Mac (classic), LF → Unix; none → the New Document default. Detection runs on the
converted UTF-8 bytes for Unicode files and on raw bytes for code-page files. Mixed files keep their
bytes; Edit > EOL Conversion rewrites all of them. The buffer's EOL type is also Scintilla's EOL mode
(`SCI_SETEOLMODE`), so Enter inserts that break: set on creation, load, reload and conversion.

Edit > EOL Conversion (`NppCommands.cpp:2974–2992`) sets the buffer's EOL type and runs
`SCI_CONVERTEOLS`, which rewrites every break that differs as one undoable change and changes
nothing (and dirties nothing) when none differs. Exception ENC-EX-8 covers its undo.

The New Document default is `EolType::osdefault` (`Parameters.h:498`): "this system's line ending",
which Notepad++'s Windows build defines as `windows` (`NppConstants.h:175`). On macOS it is **Unix
(LF)** (owner decision, 2026-11-10; `windows-mapping.md`). It applies to a new document and to a
loaded file with no line break at all; a file that has a break keeps the one it has.

## Save (ENC-SAVE-1)

`FileManager::saveBuffer` (`Buffer.cpp:1510–1746`) writes with `Utf8_16_Write` in the buffer's
`UniMode` (adding the BOM it implies; `uniUTF8_NoBOM` is written as `uni8Bit`, a straight copy,
`1573–1574`), converting from UTF-8 to `encoding` in 128 KiB chunks when a code page is set
(`1623–1638`). Characters with no mapping are converted as `WideCharToMultiByte` with flags 0 does:
best fit first, then the code page's default character (ENC-CP-1). Notepad++ shows no warning. Tessera warns first unless `warnOnLossySave` is off (MAC-SAVE-1, an exception); the bytes are the same.

Before writing, Notepad++ refuses with *not enough room* when the volume's free space is below the
document length, crediting the existing file's size on a plain Save (`Buffer.cpp:1540–1560`).

macOS adaptation (exception ENC-EX-3, data safety): Notepad++ truncates the target and writes in
place. Tessera never does:

1. Resolve the path once to a real folder and a final name (a symlink is followed and its target
   replaced; the link survives) and open the folder with `O_NOFOLLOW_ANY`; it must be the folder
   the buffer is bound to, and the name the name it is bound to. Everything after goes through that descriptor (hardening K7 and K7.1;
   VIEW-EXT-1's safety addition decides which folder and file may be replaced).
2. Free-space check as above, without the credit: the original stays on disk until the swap.
3. Create a staging directory `.tessera-<uuid>` in the folder (`mkdirat`, mode `0700`), confirm it
   is this user's directory and empty, and clear its ACL before anything is created in it (a directory's
   inheritable ACL entries would otherwise grant access beside the mode; hardening K2). Create
   `doc` in it with `O_CREAT | O_EXCL | O_NOFOLLOW`, clear its ACL, write the bytes, `fsync`.
   On iOS the sandbox can deny setting an empty ACL even on a private item. For either
   descriptor, accept `EPERM` from that operation only when `acl_get_fd_np` on the same
   descriptor reports `ENOENT` (no extended ACL). An existing ACL or any other query
   failure stops the save before writing document bytes.
4. Give the staged file the original's group (where the user belongs to it; otherwise it keeps the
   folder's group and keeps only the owner's permission bits), permission bits, ACL
   (inherited entries included), extended attributes, hidden and no-dump flags, and creation date. Its modification time is the
   save's own.
5. Swap it in with `renameatx_np(RENAME_SWAP)`, `fsync` the folder as the settings door does, and
   remove the old file and the staging directory; an entry there that is not the save's own is
   never removed (VIEW-EXT-1). The `fsync` narrows the window in which a power cut can undo the
   save. It is no guarantee: a plain `fsync` can leave the rename in the drive's cache, the macOS
   SMB client reports success for a folder's `fsync` without sending it, and its error is ignored. Once the rename succeeds the save succeeds: nothing after it
   reports a failure, which would discard the old file while the new bytes stand.
   A new file is renamed in with `RENAME_EXCL` and gets mode `0666 & ~umask`; created inside the
   staging directory, it does not take the folder's inheritable ACL entries. A kept deletion goes
   in the same way but gets, as in step 4, the group and permission bits of the file the buffer
   last read or wrote (VIEW-EXT-1, hardening K8 N6). A volume that has
   neither rename (FAT, ExFAT), or that ignores ownership (`MNT_IGNORE_OWNERSHIP`, where the
   staging directory keeps nobody out), gets a checked `renameat` instead (VIEW-EXT-1's limits).
6. If the folder does not accept the staging directory, the save fails with a typed error, the
   original stays untouched, the buffer stays dirty, and the app offers Save As. Every failure
   removes the staging directory, except an undone swap that took out another file: that file and
   the staging directory are kept and the error names the file's path. Likewise, on a volume
   without the swap, a FILE-BACKUP-1 backup moves the prior backup into its staging directory
   first; when it can be neither put back nor parked there for the undo, the staging directory is
   kept and the error names where the prior backup is.

What the swap does not keep, unlike an in-place write: the inode (other hard links keep the old
bytes), the owner when it is not the saving user, the group when the saving user does not belong to
it (only the owner's permission bits are then kept: the folder's group gains nothing, and members
of the original group whom it excluded cannot read the file through "other"), and the
setuid, setgid and sticky bits.

## Reload (ENC-RELOAD-1)

*File > Reload from Disk* on a dirty buffer asks "Are you sure you want to reload the current file
and lose the changes made in Notepad++?" (`fileReload`, `NppIO.cpp:2426–2431`; `doReload`,
`588–600`); No aborts. The reload starts from the buffer's own code page (`Buffer.cpp:1095`), so a
chosen code page survives; uchardet runs only when the buffer has none. Afterwards the buffer is
clean and in sync with the disk, and undo is empty: every load from disk, a watcher's reload
included, clears it (`loadFileData`, `Buffer.cpp:2118`, `2217–2219`). Tessera forgets Zed's undo
history after every reload it takes that is not its own save read back, and the text read becomes
the base a later conversion marker sits on (ENC-EX-8). Tests:
`convert_after_discarding_reload_is_unsaved`, `convert_after_reload_and_typing_is_unsaved`.

Fixtures compare **bytes on disk** with the reference build for every UniMode and code page.

## Read-only (ENC-RO-1)

A document is read-only in Notepad++ when the user set it (Edit › Read-Only,
`IDM_EDIT_TOGGLEREADONLY`, `NppCommands.cpp:2282-2287`) or its file carries the read-only
attribute (`Buffer.h:238`), which Notepad++ reads on open and again whenever it checks the file
(`Buffer.cpp:519`, `530-536`). Setting it read-only keeps the unsaved edits and their undo; it only
refuses edits, EOL conversion included (`NppCommands.cpp:2984`). In Tessera Edit › Read-Only is
Zed's (`Capability::Read`, which leaves the buffer dirty), and a file Tessera may not write opens
the same way (`buffer_store.rs:702-707`); the status bar shows `Read-Only` (MAC-CHROME-3).

- **Save** of a read-only document with unsaved edits writes nothing and says, under the title
  "Save failed - File is Read-Only", the file's path, then "The file is read-only and cannot be
  saved." and "Please remove read-only then save your file." (`fileSave`, `NppIO.cpp:1775-1787`;
  `english.xml:1639-1641`). A clean one is not saved and nothing is said (`1775`). A file made
  unwritable after it opened is refused by the writer with the same words.
- **Save All** saves every other document and names each read-only one in its "Failed to save"
  prompt, as `fileSaveAll` runs `fileSave` on every tab (`NppIO.cpp:1958-1990`).
- **Close, window close and quit** ask about a read-only document's unsaved edits as about any
  other (`fileClose`, `NppIO.cpp:1155-1172`; `fileCloseAll`, `1228-1266`, from `WM_CLOSE`,
  `NppBigSwitch.cpp:2964`), and Cancel keeps it. Yes there is refused in the words above with no
  Save As panel, and the close or quit stops (`NppIO.cpp:1165-1166`, `1277-1278`).
- The Encoding menu's "Save Current Modification" saves through `fileSave`
  (`NppCommands.cpp:3169-3172`), so a read-only document is refused there too and nothing is read
  again; Tessera's save writer refuses every save of a read-only document but a Save As.
- Save As writes a read-only document to the chosen file: `fileSaveAs` (`NppIO.cpp:1994`) has no
  read-only check, the only one being `fileSave`'s (`1777`).

Tests: `toggle_blocks_edits_and_restores`, `unwritable_file_opens_read_only`,
`save_on_a_read_only_edit_says_why`, `save_all_saves_past_a_read_only_edit`,
`save_refuses_a_file_made_unwritable`, `character_set_does_not_save_a_read_only_edit`,
`quit_asks_about_a_read_only_edit`, `window_close_asks_about_a_read_only_edit`,
`window_close_with_dont_save_closes`, `closing_a_read_only_tab_asks`,
`window_close_saves_a_read_only_edit_as_the_chosen_file`.

## Code page tables (ENC-CP-1)

`WcharMbcsConvertor` (upstream `MISC/Common/Common.cpp:396–600`) calls `MultiByteToWideChar` and
`WideCharToMultiByte` with flags 0, and `MultiByteToWideChar` with `MB_ERR_INVALID_CHARS` to find a
character cut at the end of a chunk (`430–447`). NppCore keeps those function bodies as upstream
wrote them and implements the two Win32 calls (and `IsDBCSLeadByteEx`) over one table per code
page, generated by `tools/` from pinned source files whose SHA-256 is recorded; CoreFoundation and
ICU are not used for these code pages, and an unknown code page is an error, never a substitute.

| Code pages | Source | Directions | Status |
|---|---|---|---|
| 874, 932, 936, 949, 950, 1250–1258 | Microsoft, unicode.org `MAPPINGS/VENDORS/MICSFT/WindowsBestFit/bestfit*.txt` | both, with best fit and `CPINFO` default characters | Microsoft data; verify on the oracle |
| 437, 737, 775, 850, 852, 855, 857, 860–863, 865, 866, 869 | Microsoft, unicode.org `MICSFT/PC/CP*.TXT` | round trip, default `?` | best fit unverified |
| 720 | Python `encodings/cp720.py` (generated on Windows by `genwincodec.py`) | round trip, default `?` | unverified |
| 858 | 850 with `0xD5 ↔ U+20AC` | round trip, default `?` | unverified |
| 28591–28599, 28603–28605 | unicode.org `MAPPINGS/ISO8859/8859-*.TXT` | round trip, default `?` | best fit unverified |
| 20866, 21866 | unicode.org `VENDORS/MISC/KOI8-R.TXT`, `KOI8-U.TXT` | round trip, default `?` | unverified |
| 10007 | unicode.org `VENDORS/APPLE/CYRILLIC.TXT` | round trip, default `?` | Windows' table may differ; unverified |
| 51949 | 949 restricted to lead and trail bytes `A1–FE` | round trip, default `?` | unverified |

Findings in the Microsoft data: `bestfit932.txt` declares two lead-byte ranges and lists the second
(`0xE0–0xFC`) only after the first range's `DBCSTABLE` blocks (line 5288), so the generator must
accept a range record at that point. It assigns lead bytes from the `DBCSRANGE` records, by table
order, and checks each against the block's comment. It has no best-fit record for U+0100, so U+0100 saves
as `?` in 932 (not `A` as in 1252).

Invalid or unassigned input bytes convert to the table's default Unicode character (`?`, or U+30FB
for 932), and fail the `MB_ERR_INVALID_CHARS` call. DBCS lead bytes come from the `DBCSRANGE`
sections. Assumption until the oracle runs: a lead byte followed by an invalid trail byte yields one
default character and the trail byte is converted on its own.

The oracle task: dump `MultiByteToWideChar` for every byte and lead/trail pair and
`WideCharToMultiByte` for every BMP code point, flags 0, for all 46 code pages on the reference
Windows build; every row above stays unverified until its dump matches.

## Encoding menu (ENC-MENU-1)

*Encode in …* (`NppCommands.cpp:2995–3101`), `um` = the chosen mode:

- *Encode in ANSI* reads the file again in this Mac's ANSI code page (CFG-DEV-7, ENC-SYS-1).
- No code page on the buffer: if `um` differs from the current mode, set it; mark the buffer dirty
  unless the choice is *UTF-8* on a `uni8Bit` buffer. The text is not touched, nothing is reloaded,
  and dirty is never cleared (`3091–3098`).
- A code page on the buffer (`3036–3089`):
  1. Dirty: ask *Save Current Modification* ("You should save the current modification. All the
     saved modifications cannot be undone. Continue?"); Yes saves and empties undo, No aborts.
  2. Undo available: ask *Lose Undo Ability Warning* (same text); No aborts.
  3. Clear the code page, set `um`, and reload from disk with uchardet off. The reload's detection
     (BOM, then `determineEncoding`, then ENC-SYS-1) sets the final mode and code page.

*Character sets* (`NppCommands.cpp:3103–3201`): the same two prompts (on an untitled buffer, Yes
opens Save As); then, if the buffer is clean, set the code page, set `uniUTF8_NoBOM` and reload from
disk with uchardet off (an untitled buffer just keeps the code page). A buffer still dirty after the
prompts is left unchanged. The 46 code pages are in 16 groups as in `Notepad_plus.rc`.

*Convert to …* (`NppCommands.cpp:3203–3430`): converts the text to the target mode and marks the
buffer dirty; undo is emptied and the save point itself is marked dirty (`3421–3424`), so typing and
undoing back to the conversion leaves the buffer dirty. *Convert to ANSI* writes the text in this Mac's ANSI code page (CFG-DEV-7).

Tessera marks a format change unsaved with the marker transaction of ENC-EX-8, forgotten at once so
undo never reaches it; *Encode in* and *Character sets* forget all undo after their reload. Tests:
`convert_dirties_and_empties_undo`, `encode_in_keeps_undo_of_earlier_edits`,
`character_set_reloads_with_code_page`, `lossy_save_warns` (MAC-SAVE-1).

Notepad++ asks on a dirty document and empties undo after saving (`3040–3056`), then reloads on
its UI thread (`3085`), so nothing typed reaches the reload. Zed reloads in the background, so
Tessera keeps Notepad++'s outcome in two layers. Safety: the reload starts in the same update that
finds the buffer clean, and the vendored `language` (ADR 0016) abandons it if anything is typed
while it reads (`reload_in_flight_keeps_typed_edit`); the command then ends with the old
encoding, the typed text and its undo kept, and says so. Typing: every editor of the document, in
every window, is read-only from the command until it ends, an editor opened meanwhile included,
and the unlock enumerates the editors again however the command ends, so a split made meanwhile
(which copies the flag, `editor/src/items.rs:880-889`) is editable too. Tests:
`typing_during_reinterpretation_is_refused_not_lost`, `editor_opened_during_reinterpretation_starts_locked`,
`text_typed_during_reinterpretation_is_kept`.

## Save As and new documents (ENC-SAVEAS-1)

- A new document is `new N`, N the lowest number no untitled tab uses
  (`FileManager::nextUntitledNewNumber`, `Buffer.cpp:1747-1790`), in the New Document format:
  UTF-8 without BOM and this system's EOL (`Parameters.h:496-503`). The status bar shows it.
- Every save is its buffer's own ([ADR 0018](../adr/0018-vendored-project-save-identity.md)):
  Zed hands Tessera's writer the buffer it saves (`buffer_store.rs:389-455`), and the writer
  encodes that buffer's text in its document's format, both taken in the turn Zed takes the
  version it marks saved (`402-406`). Save As therefore writes the document in its own format and
  keeps it, and two open documents with the same text are never confused, whatever order their
  writes land in. A save held until after its buffer moved to another path still lands in the
  format it took, and does not count as written for the document's new file. After Save As the
  tab and the title name the file, and the number is free again.
- Save As onto a file another tab has open is refused: an error, that tab shown, nothing saved
  (`NppIO.cpp:2048-2088`). The path panel (`use_system_path_prompts` off) checks the other tabs,
  and the writer checks again when the save starts. Zed would close the other tab unasked in the
  same pane, and leave both holding the path across panes (`pane.rs:2507-2510`). The error shows
  the tab that has the file in whichever window holds it (`NppIO.cpp:2085`).
- A Save As the writer refuses changes nothing: the document keeps its path and Save still writes
  there, as Zed keeps the old file (`buffer_store.rs:419`, `442-453`). The registry records a save
  only after safe_save has written it.
- Every claim on a file is in one table (Codex m1h):
  - a document's path;
  - each Save As write of it that landed and that Zed has not yet given the buffer;
  - a file Zed is loading a buffer for, from before its read until the load ends
    (`BufferLoads`, ADR 0018).
- Raw Zed `Fs` mutations may touch only Tessera's data folder and the system temporary
  folder; every user-folder path is refused with its name and “Tessera doesn't let Zed change
  user files”. This applies even to a file no tab has open. Resolved ancestors, rather than
  lexical prefixes, define the boundary. The full caller audit is in ADR 0018. No performed
  Notepad++ feature requires a raw user mutation. Save a Copy As and Move to Recycle Bin are
  Documents operations under the save door (`crate::fs::save_copy`, `crate::fs::trash`):
  - Save a Copy As (`NppCommands.cpp:452-454`; `NppIO.cpp:2048-2055`) encodes the buffer as
    Save does and writes it through safe_save. The document's path, binding, unsaved state and
    title stay (`Buffer.cpp:1706-1710` returns before renaming or cleaning the buffer). A
    destination another document claims is refused; a new or unclaimed file, or its own, is
    written.
  - Move to Recycle Bin (`NppIO.cpp:2346-2380`) trashes the file only when the document is its
    sole claimant and the name still holds the inode the document is bound to; then its claim
    and binding go and its tabs close in every window without asking.
  - Rename stays missing; it must be such an operation too, not a raw Fs call.
- Within the internal folders, the same shared raw boundary also refuses claimed files and
  folders containing them. A document opened from a temporary folder keeps the same protection.
- A pending buffer load blocks **every** writer on that file, including its current owner's
  ordinary Save, until the load has registered or failed. Tessera refuses that save with a
  message naming the open/loading path; the document stays unsaved and the user can retry.
- Two Save As may run at once. The first document to land takes the file; a different document's
  save is refused. Each outstanding save has its own id, including two saves by one buffer to
  the same destination: adopting one never releases the other's claim.
- Zed's save continuation owns the writer's guard through file adoption and marking the buffer
  saved. Every end releases exactly that save id: adoption, failure, cancellation, or dropping
  the continuation after its successful writer tail. A dropped continuation after a landed write
  leaves the destination bytes on disk, but the document keeps its old path and has not been
  marked saved by that attempt. It may still be dirty from its earlier edits. The destination
  is free for another Save As; no permanent reservation remains.
- Loads also carry unique ids; releasing one removes only that id. A load that fails or builds
  no buffer leaves no claim. A project search reads files and claims nothing.
- Files compare by identity: device/inode while present (including hard links), otherwise the
  resolved place, normalized to Unicode NFC and case-folded where the volume ignores case
  (`_PC_CASE_SENSITIVE`). If the parent was deleted, the nearest existing ancestor is resolved
  and probed, and the missing suffix is normalized by the same rule. A write is refused on the
  file a claim's name resolves to now, on the file it resolved to at Tessera's last read or
  write (the remembered place), on a folder holding either, and on the literal name. A target
  that cannot be resolved is refused to everyone. The rule and its limits are in ADR 0018,
  "Claims".
- The document takes the path when Zed gives its buffer the file (`FileHandleChanged`,
  `buffer_store.rs:443`), never from a write. Only the matching save guard releases its claim.
- Encoding commands run one at a time per document, as Notepad++'s do on its UI thread: a second
  one while the first reads again is ignored.
- m1i regression tests: `m1i_adoption_releases_only_its_save_id`,
  `m1i_pending_load_blocks_its_owner_save`, `m1i_deleted_unicode_and_parent_aliases_stay_claimed`,
  `m1i_drop_after_successful_tail_releases_claim`, `m1i_raw_mutations_are_confined_to_internal_folders`.
- Tests: `untitled_reuses_lowest_free_number` (npp_core), `save_as_keeps_format_between_identical_twins`,
  `tab_shows_file_name_after_save_as`, `save_as_onto_an_open_file_is_refused`, `failed_save_as_keeps_the_old_path`,
  `ended_save_as_releases_its_path`, `save_as_after_reload_ends_with_the_file`,
  `fs_writes_raw_only_where_no_document_is_open`, `second_encoding_command_waits_for_the_first`,
  `save_as_onto_a_file_open_in_another_window_shows_it`, `held_own_save_survives_save_as_and_a_twin_convert`,
  `held_save_as_survives_second_save_as_and_a_twin_convert`, `save_as_that_never_writes_leaves_nothing`,
  `owner_save_keeps_its_format_while_a_save_as_claims_its_file`,
  `held_save_as_write_lands_in_its_own_format`, `second_save_as_orphans_a_held_write`,
  `random_interleavings_keep_formats_and_text`,
  `raw_write_between_a_save_as_landing_and_its_adoption_is_refused`,
  `save_as_onto_a_file_being_opened_is_refused`, `every_unadopted_save_as_keeps_its_file`,
  `held_save_onto_a_file_another_document_took_is_refused`, `one_file_in_two_windows_saves_from_each`,
  `save_as_onto_a_file_a_search_read_goes_ahead`, `opens_that_build_no_document_leave_no_claim`,
  `save_as_dropped_after_landing_leaves_no_claim`, `save_as_whose_tail_fails_leaves_no_claim`,
  `copy_onto_a_hard_link_of_an_open_file_is_refused`,
  `raw_write_to_another_case_of_a_deleted_open_file_is_refused`,
  `file_ids_compare_files_not_spellings` (safe_save), and the seam probe
  `hooked_save_matches_write_file`.

## Documented exceptions (M1)

- ENC-EX-1 — end of file inside a multibyte character (code-page files): upstream copies the carry
  bytes from `data + blockSize - incomplete` even after a short final block (`Buffer.cpp:2351`) and
  re-processes stale or uninitialised bytes, so its output is not deterministic. Tessera carries the
  real tail and, at end of file, converts the dangling bytes once with the lenient (flags 0)
  conversion, so no bytes vanish or repeat. Fixture `ENC-EOF-01`.
- ENC-EX-3 — atomic save, never in place (ENC-SAVE-1).
- ENC-EX-5 — UTF-8 file whose first block ends inside a character (data safety). Notepad++ judges
  the first 131,076-byte block alone, and a sequence cut by the block's end counts as invalid
  (`Utf8_16.cpp:73–102`), so a BOM-less UTF-8 file is loaded as the default code page
  (`Buffer.cpp:2305–2339`); with a double-byte default the next save rewrites its bytes. Tessera
  leaves a truncated sequence at the very end of block one out of the UTF-8 check and of the bytes
  given to uchardet, when the file continues. Any other invalid byte is judged as upstream does.
  Fixture ENC-EX5-01/02: 131,075 `a` + `F0 9F 98 80 0A` under defaults 1252 and 932 loads as UTF-8
  and saves byte-identical.
- ENC-EX-7 — a file Tessera cannot write back as it read it opens read-only (data safety).
  Notepad++ opens and rewrites such files: bytes that are not UTF-8 after a UTF-8 BOM or past the
  first block pass through to Scintilla, malformed UTF-16 is dropped or turned into other bytes
  (`Utf8_16.cpp:716–764`), and a code page that cannot hold a byte gives its default character
  on load (ENC-CP-1, `Buffer.cpp:2292–2298`), which the next save writes (`1623–1638`). Tessera
  opens the file read-only
  when Rust text cannot hold its bytes or when re-encoding the decoded text would not give back the
  same bytes (`npp_core::doc::Loaded::lossless`), shows the reason in the status bar, and refuses
  its save; it is never rewritten silently. Choosing a character set from the Encoding menu reloads
  it in that code page (ENC-RELOAD-1; `NppCommands.cpp:3192-3198`), even when no format could be
  read at all, and the document is editable again if that reading holds. Tests:
  `lossy_and_undecodable_files_open_read_only`, `character_set_recovers_an_undecodable_file`.
- ENC-EX-8 — undoing an EOL conversion also restores the EOL mode. In Notepad++ the undo restores
  the breaks' bytes but `setEolFormat` is not undone, so the status bar keeps the new EOL and Enter
  inserts it. Tessera's conversion is one transaction (a character of the loaded text replaced by
  itself) whose undo and redo switch the whole format, endings and mode together. When no loaded
  text is left to carry it, the conversion applies at once, outside undo. Tests:
  `to_mac_saves_cr_and_dirties`, `undo_restores_ending_and_clean`.
  The Encoding menu's format changes use the same marker outside undo; while undo is empty any
  character may carry it, and a document of line breaks only has none, so its format changes
  without dirtying it.
  Zed marks saved the version it took when Save started (`buffer_store.rs:402-406`, `453`) and
  marks a reload clean when the text matches (`buffer.rs:1756`). A save writes the format the
  document had in that same turn (ADR 0018), so a conversion made while the save waits is not on
  disk and leaves the document unsaved. The registry records the version whose format reached
  disk (saves are written one at a time, so its last write is the file) and
  makes that Zed's saved version after each save and each reload of its own bytes: a document is
  clean exactly when it is structurally what is on disk, whatever characters a conversion
  replaced. Tests: `save_racing_a_conversion_keeps_clean_true`,
  `queued_saves_around_a_conversion_end_true`, `own_reload_after_undo_keeps_unsaved`.
  Zed may reload Tessera's own save (a late watcher event: `ReloadNeeded`, `buffer.rs:1809`,
  `project.rs:4130-4133`); Notepad++ never does, so after that event bytes exactly as Tessera
  last wrote them leave the document as it was: its conversions, exception anchors and undo stay.
  A watcher reload whose read fails leaves no mark, and every other reload (File > Reload, a
  close's Discard, `pane.rs:2433-2447`) takes the format from disk, as Notepad++ does
  (`Buffer.cpp:1094-1137`). A reload Zed abandons for an edit made while it read (ADR 0016) leaves
  the document as it was. Residual: File > Reload of unchanged bytes that races a pending watcher
  reload may keep the document's format instead of reading it again; it never marks the buffer
  clean against other bytes. Tests: `reloading_own_save_keeps_the_document`,
  `explicit_reload_takes_the_format_from_disk`,
  `unfinished_watcher_reload_never_keeps_a_later_conversion`, `abandoned_reload_keeps_the_document`.
- ENC-EX-9 — closed (fix P): a window close and a quit ask Notepad++'s question through Tessera's
  close sequence, so Yes on a read-only document is refused in ENC-RO-1's words and stops them,
  as a close of one tab does (`closing_a_read_only_tab_asks`, `quit_asks_about_a_read_only_edit`,
  `window_close_asks_about_a_read_only_edit`, `window_close_refuses_to_save_a_read_only_edit`).

Not an exception, recorded so nobody "fixes" it: `Utf8_16_Write::convert()` reads past its input
(`Utf8_16.cpp:492–498`), but Notepad++ saves through `writeFile`, so the façade reproduces
`writeFile`'s loop over the vendored `Utf8_Iter` and `k_Boms`; saved bytes equal Notepad++'s.

## Implementation

The Swift build's NppCore (archived) vendors `Utf8_16.cpp/.h`, `uchardet/`, `EncodingMapper.cpp/.h`, `Utf8.h` and
`NppConstants.h` unchanged, with compat shims for `Parameters.h`, `FileInterface.h`, `Common.h`
(`WcharMbcsConvertor`, ENC-CP-1) and `IsTextUnicode`. Each is a row in
its portability ledger (`archive/swift/docs/portability-ledger.csv`, removed in 0.6.0).
