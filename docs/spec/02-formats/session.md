# 02 — `session.xml` and snapshot backups (M2)

Owner of the format in Notepad++ v8.9.9: `NppParameters::getSessionFromXmlTree`
(`Parameters.cpp:3416`, reader) and `NppParameters::writeSession` (`Parameters.cpp:4830`, writer).
Snapshot payloads: `FileManager::backupCurrentBuffer` (`Buffer.cpp:1287–1434`). Every rule below is
unverified until its fixture exists ([14-conformance.md](../14-conformance.md)).

## Location

`<settings>/session.xml`, never moved to the cloud folder. A named session saved through File >
Save Session uses the same schema at a user-chosen path. Snapshot payloads live in
`<settings>/backup/`, which Tessera keeps 0700 with every file in it 0600 (MAC-REST-1 in
[12-macos-integration.md](../12-macos-integration.md)).

## Schema (as v8.9.9 writes it)

```xml
<?xml version="1.0" encoding="UTF-8"?>
<NotepadPlus>
    <Session activeView="0">
        <mainView activeIndex="0">
            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0"
                  offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="no"
                  filename="C:\src\a.cpp" backupFilePath="" originalFileLastModifTimestamp="0"
                  originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no"
                  mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1"
                  mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512"
                  mapWrapIndentMode="-1" mapIsWrap="no">
                <Mark line="12" />
                <Fold line="3" />
            </File>
        </mainView>
        <subView activeIndex="0" />
        <FileBrowser latestSelectedItem="…">
            <root foldername="C:\src">
                <expanded path="C:\src\lib" />
            </root>
        </FileBrowser>
    </Session>
</NotepadPlus>
```

The file is pugixml's (`NppXml.h:47-48`): the declaration `createNewDeclaration` makes
(`NppXml.h:221-225`) with no space before `?>`, a four-space indent, every attribute on one line
(wrapped above for reading), ` />` for an empty element and CR LF line ends; the layout rules are
[stylers.md](stylers.md) STYLE-WRITE-2.

Attribute order above is the writer's order (`Parameters.cpp:4893–4926`); Tessera writes the same
order so files diff cleanly against Notepad++'s.

| Attribute | Meaning | Rule |
|---|---|---|
| `activeView` | 0 main, 1 sub | |
| `activeIndex` | active tab of that view | |
| `firstVisibleLine`, `xOffset`, `scrollWidth`, `wrapCount` | per-view scroll state | restored on the view, not the buffer |
| `startPos`, `endPos`, `selMode`, `offset` | selection in **byte** positions; `selMode` is Scintilla's `SC_SEL_*` | |
| `lang` | the Language menu's **text** for the language (`C++`, `Shell`, `None (Normal Text)`; `getLangFromMenu`, `Notepad_plus.cpp:7387–7404`), the UDL name for UDLs; not the `langs.xml` name | read back through the menu; an unknown value restores plain text and is kept ([langs.md](langs.md), "Names of a language", LANG-SESSION-1) |
| `encoding` | code page, `-1` = none (UniMode is re-detected on load) | |
| `userReadOnly` | written as `isUserReadOnly && !isMonitoring` (`Parameters.cpp:4903`): the user's flag only, never the file's own read-only attribute | a file in tail -f mode does not persist as read-only; restore sets the user flag, and the file's flag still applies |
| `filename` | full path, or the untitled name (`new 1`) | Windows paths kept verbatim when unresolvable ([windows-mapping.md](../windows-mapping.md)) |
| `backupFilePath` | snapshot payload path, empty when clean | |
| `originalFileLastModifTimestamp` / `…High` | FILETIME low/high 32 bits (100 ns since 1601-01-01 UTC) | converted to and from `Date`; fixture covers rounding |
| `tabColourId` | -1 none, 0–4 tab colours 1–5 | |
| `RTL` | document text direction | `yes` = right to left, otherwise left to right. Restoring a session replaces the locale default. Both panes share the document's direction. If imported entries for a clone disagree, the sub-view entry wins (`NppIO.cpp:2619,2761`, `Parameters.cpp:3635,4909`). Capturing reads the document flag (`Notepad_plus.cpp:6643`). |
| `tabPinned` | yes/no | |
| `untitleTabRenamed` | written only when an untitled tab was renamed (`yes`) | |
| `map*` | Document Map position | written even when unused; preserved |
| `Mark@line` | bookmarked lines (marker 20) | |
| `Fold@line` | folded header lines | |

Unknown attributes and elements are preserved on rewrite (semantic round-trip, [00-overview.md](../00-overview.md)).

## Write procedure (SES-WRITE-1)

1. If `session.xml` exists, copy it to `session.xml.inCaseOfCorruption.bak`
   (`SESSION_BACKUP_EXT`, `Parameters.cpp:654`), clearing a read-only flag first.
2. Write the new document.
3. Reload it and parse it with the reader ("double checking", `Parameters.cpp:4965–4975`).
4. If the write or the check failed and the backup exists: move the failed file to
   `session.xml.fail2Load` and restore the backup (`ReplaceFile`, `Parameters.cpp:4986–4995`).

macOS: step 2 writes to a temporary file and renames atomically; steps 1, 3 and 4 are kept so the
same recovery files appear.

## Read procedure (SES-READ-1)

- A file that fails to parse falls back to `session.xml.inCaseOfCorruption.bak`.
- The recovery safety adaptation SES-EX-2 below also covers an absent primary with a readable
  corruption backup.
- Network paths are checked against `serverWhiteList.xml` (`NetworkPathsAlwaysAction` = `?` ask,
  `!` never, `*` always). On macOS this applies to paths under `/Volumes/` that are network mounts.
- Missing files are kept in the session when *KeepSessionAbsentFileEntries* is on.

## Snapshot payloads (SES-SNAP-1)

- Enabled when *Remember current session* and *Enable session snapshot and periodic backup* are on
  and the app was not started with `-nosession` (`Parameters.h:870`). Period:
  `snapshotBackupTiming`, default 7000 ms (`Parameters.h:873`).
- Only the active buffer is written, when it is dirty and changed since its last snapshot; the
  moments and rules are in [03-editing.md](../03-editing.md) VIEW-SNAP-1. Tessera writes every
  such buffer (SES-EX-3). The first write names the
  payload `<settings>/backup/<file name>@<YYYY-MM-DD_HHMMSS local time>` (`Buffer.cpp:1309–1340`),
  stores that path in the buffer and rewrites `session.xml`; later writes reuse it.
- Payload bytes are the document written with the buffer's UniMode, except that `uniUTF8_NoBOM`
  is written as `uni8Bit` so Scintilla's bytes are copied unconverted (`Buffer.cpp:1303–1304`).
- On launch a buffer with `backupFilePath` loads from the payload, marked dirty, and keeps the
  original `filename` and `originalFileLastModifTimestamp`; the launch check then asks the dirty
  reload question when the disk file's time differs (VIEW-LAUNCH-1). Recovery never overwrites a
  file on disk.
- A payload is deleted when its buffer is closed in snapshot mode (not when only a clone closes,
  `NppIO.cpp:1178–1183`), and at the buffer's next snapshot moment once it is clean again (saved),
  `Buffer.cpp:1414–1426`. Tessera retires a closed buffer's payload in a snapshot moment that the
  close itself starts (`lifecycle::tab_closed` on `pane::Event::RemovedItem`), so the next
  `session.xml` stops naming it and a crash after No never restores the discarded draft; a moment
  already writing, or quit, leaves it to the next one.

## SES-EX-1 — Snapshot names must not overwrite another buffer's payload

The pinned upstream names a new payload with the basename and whole-second local time
(`ScintillaComponent/Buffer.cpp:1309–1336`). Two different files with the same basename can
therefore choose the same path. Tessera preserves the normal name when it is available; on a
collision it adds the first unused numeric suffix (`-2`, `-3`, …) after the timestamp and reserves
the new path exclusively. Subsequent snapshots reuse that buffer's own reserved path.

This is a data-safety adaptation: one buffer must never replace another buffer's recovery bytes.
The `session.xml` schema is unchanged and records the actual `backupFilePath`. The upstream reader
uses that path and filename (`Parameters.cpp:3540–3620`), without interpreting a timestamp suffix.
The fixture snapshots two distinct `report.txt` documents at one fixed instant, then restores both
and verifies their different contents and their unchanged original files.

## SES-EX-2 — Recovery must retain the last readable session

Upstream's backup/write/check/replacement sequence is specified in SES-WRITE-1 above
(`Parameters.cpp:4833–4997`). Tessera must not copy an unreadable primary over a readable backup.
When recovery quarantines the primary, failure or interruption before restoring it can leave
only `session.xml.inCaseOfCorruption.bak`. A subsequent launch must read that backup, and the next
write must preserve the recovered document's unknown XML. A backup must parse before it is treated
as the last readable session; recovery must not consume its only readable copy.

This deliberately extends fallback to an absent primary with a readable backup. Normal session
files and their schema are unchanged. The fixture injects a failure between quarantining a corrupt
primary and restoring a good backup, constructs a fresh reader, and checks both recovery and the
next rewrite's unknown XML. Tests: `npp_core` `ses_ex_2_interrupted_recovery` (the pure functions) and, on disk through
the real launch, snapshot and quit, `lifecycle::tests::a_corrupt_session_recovers_from_its_backup_through_quit_and_launch`.

## SES-EX-3 — Every dirty document is snapshotted, not only the active one

The pinned upstream snapshots only the current buffer (`FileManager::backupCurrentBuffer`,
`ScintillaComponent/Buffer.cpp:1287–1289`, called before a tab or view switch at
`Notepad_plus.cpp:5068` and `:5269`, by the timer and at quit). An edit to another buffer waits
for that buffer's next activation, so a crash before it loses the edit. Zed edits documents that
are not active as a matter of course: project-wide Replace All edits every matching buffer, tab or
no tab (`ProjectSearchView::replace_all`, `search/src/project_search.rs:1442`), and Tessera does not
track which of Zed's paths do so.
At each snapshot moment Tessera therefore writes the payload of every dirty document changed since
its last payload, with SES-SNAP-1's naming (and SES-EX-1's collision rule), bytes and
`session.xml` rewrite, and deletes the payload of every document clean again. Payloads are written
by `safe_save` in `backup/`, the folder at 0700 and each payload at 0600.

This is a data-safety adaptation: a crash must not lose edits made in a tab the user did not
activate. The schema is unchanged; a session written this way reads in Notepad++ as one with more
payloads. Tests (plan ticket 4): `read_only_document_with_edits_is_snapshotted`,
`backup_is_0700_files_0600`; the fixture is VIEW-09 with edits in two tabs, both restored.

## Tessera's reader and writer (M2)

`npp_core::formats::session` holds the format; the file steps stay with the app.

- SES-READ-2. The reader is `getSessionFromXmlTree`: `<NotepadPlus>` and its first `<Session>` are
  required (`Parameters.cpp:3421-3427`), else `FormatError::WrongRoot` or `NoSession`. Defaults
  are `Position`'s and `MapPosition`'s (`Parameters.h:86-120`; `scrollWidth` 1, `wrapCount` 0,
  `map*` -1, `mapKByteInDoc` 512). Positions and `map*` are pugixml's `as_llong`; `encoding`,
  `tabColourId`, `activeView` and `activeIndex` its `as_int` (the last two applied only when
  `>= 0`); both timestamp halves `as_ullong` cut to 32 bits (`:3619-3622`), so `4294967296` reads
  0, a negative 0 and an overflow `0xFFFFFFFF`. Booleans are `yes` exactly (`:718-729`). A `<File>`
  without `filename` is skipped; a `<Mark>` or `<Fold>` line of -1 or less is dropped
  (`:3637-3655`). A File Browser root needs a folder name; an expanded path must be non-empty,
  start with the root and not repeat, ignoring case (`:3667-3749`; Tessera lower-cases with
  Unicode rules where upstream uses the system locale). `lang`, `Mark`, `tabColourId` and `map*`
  are kept in the model as read and written back unchanged (plan open question 5).
- SES-WRITE-2 (Tessera deviation, semantic round trip). The writer is `writeSession`'s document
  (`Parameters.cpp:4863-4959`), built new from the model as upstream does. Tessera then carries
  over from the file the session was read from every attribute the writer does not write
  (appended after the known ones, in file order) and every child element of a name it does not
  write at that place (appended after the known children). A `<File>` takes the content of the
  element its entry was read from (`FileEntry::origin`, set by the reader), in whichever view it
  now is; an entry with no origin (a new tab) takes none, even when an old one has its name.
  Callers that rebuild the session from the workspace assign it to the `SessionFile` they read
  (`file.session = rebuilt`; `SessionFile::from` starts with no file and carries nothing), pass
  each entry's origin through, and copy
  `map` from the entry it came from, which Tessera cannot restore; `lang`, `tabColourId`,
  `marks`, `folds` and `firstVisibleLine` come from the editor (03-editing.md VIEW-SESSION-1).
  Tessera's own rebuild passes no origin yet (open). `<Mark>` and `<Fold>` take the content of the old one with the same
  line; a `<root>` takes the content of the element it was read from (`BrowserRoot::origin`) and
  an `<expanded>` that of its path. Carried content keeps its namespaces: an attribute or subtree that uses a
  prefix (or an unprefixed element name, the default namespace) gets the declaration that bound
  it where it was read, unless that binding is already in force at its new place; the
  declaration on the carried element overrides a different binding of an ancestor. A
  declaration the writer adds that two or more children of an element it emits share moves to
  that element, the nearest one all of them share, so 1,024 tabs moved out of the view that
  declared their prefix need one declaration and stay under the reader's 1,024 (STYLE-READ-4).
  It does not move onto an element that declares or uses the prefix, past a sibling that relies
  on the binding above, or into a copied subtree; a default declaration never moves, since the
  writer's own element names are unprefixed, nor onto an element at 256 attributes. Where it
  cannot move (moved tabs each carrying an unprefixed child of a default namespace, or next to a
  tab relying on another binding of the prefix), more than 1,024 such tabs are the writer's
  `TooManyNamespaceDeclarations` (SES-WRITE-3). Each old element is used once, and
  nothing is matched by position. Comments and text directly inside known elements are not
  kept, as upstream's new document keeps none. The File Browser is written when the model has
  one (`_includeFileBrowser` is the caller's, `NppIO.cpp:2937`); its expanded paths keep file
  order, where upstream's `unordered_set` has none. Save Session fills it with the Folder as
  Workspace roots, selected item and expanded folders when the user asks, and Load Session
  restores them (07-panels, FAW-SESSION-1);
  session.xml never carries it, as in Notepad++ (`config.xml` keeps those roots).
- SES-READ-1 in Tessera (`session::load`): the primary when it parses, else the backup when it
  parses, else the primary's error; an absent primary with a readable backup reads the backup
  (SES-EX-2). Upstream also moves the backup over the primary (`Parameters.cpp:1845-1876`);
  Tessera only reads it, so the last readable copy is never consumed.
- SES-EX-2's write half (`session::before_write`): a primary that parses is backed up; one that
  does not is quarantined to `.fail2Load` and the readable backup restored over it, never copied
  over the backup; with no primary, a readable backup is restored first. Upstream copies whatever
  the primary holds (`Parameters.cpp:4842-4858`).
- The payload loader (`lifecycle::open_session`) confines `backupFilePath` to `<settings>/backup/`
  (`Parameters.cpp:3575-3617`): a path whose real parent is not that folder loads nothing. The
  model keeps the path as written. Not done at launch restore: the network-path questions
  (SES-READ-1).
- SES-05. `FileTime` is the two halves; conversion to `SystemTime` is exact at 100 ns, rounds a
  finer time toward the past, and refuses a time before 1601-01-01. 1970-01-01 is
  `116444736000000000` (`EPOCH_DIFF`, `ScintillaComponent/Buffer.cpp:96`). The halves are stored
  as read, whatever their value.

- Reader bounds. [stylers.md](stylers.md) STYLE-READ-4 to STYLE-READ-6 apply to `session.xml`,
  except the totals: 4,000,000 attributes and 4,000,000 nodes in all (the other formats: a
  million each). A `<File>` is 28 attributes (29 for a renamed untitled tab) and each `<Mark>`
  and `<Fold>` one more, so about 140,000 tabs stay readable; 64 MiB, 64 levels, 256 attributes
  on one element and 1,024 namespace declarations are unchanged. Decided by the coordinator,
  2026-11-16.
- SES-WRITE-3 (decided by the coordinator, 2026-11-16, revised the same day). Every entry, File
  Browser root and expanded path is written, as `writeSession` writes them
  (`Parameters.cpp:4889-4891`, `:4944-4956`), and whatever `SessionFile::to_bytes` returns,
  `load` reads back:
  - a character XML 1.0 cannot carry is written as pugixml writes it: a control character in an
    attribute as two decimal digits, `&#01;` (`pugixml.cpp:4061-4068`, classes at `:1964-1965`),
    U+FFFE and U+FFFF raw (`:1974`). The reader takes both back as pugixml does (stylers.md
    STYLE-READ-5), so a `lang` of `C\u{1}` or a payload path with U+FFFF keeps its tab and its
    backup;
  - a value ends at U+0000 on both sides, as in pugixml: the writer stops there (`while (*s)`,
    `:4020`) and the reader's `&#0;` ends the value it is read into;
  - a root with an empty folder, and an expanded path the reader drops (empty, not under its
    root, or repeated ignoring case, `Parameters.cpp:3725-3743`), are written and dropped on the
    next read, as upstream does, so the second write is the first fixed point;
  - `activeView` or `activeIndex` above `i32::MAX`, or a `<Mark>` or `<Fold>` line above
    `i64::MAX`, is `FormatError::OutOfRange`, since the reader reads them as `int` and
    `int64` (SES-READ-2; Tessera deviation: upstream's numbers cannot get there);
  - the writer parses its own output with the reader before returning it; output past a bound
    is that bound's error (`TooLarge`, `TooManyAttributes`, …), and the caller keeps the session
    it has.

Tests: `crates/npp_core/tests/session.rs`. No `session.xml` captured from Notepad++ is in the
repository; the expected bytes are written by hand from the writer and pugixml's layout.

### Snapshots (M2, ticket 4)

`npp_core::snapshot::payload_name` names a payload (`Buffer.cpp:1318-1336`) with SES-EX-1's
suffix; `crates/tessera/src/lifecycle.rs` runs the moments, in snapshot mode only
(`isSnapshotMode() = _isSnapshotMode && _rememberLastSession && !-nosession`,
`Parameters.h:871`; Tessera's `isSnapshotMode` starts `no`, config.md CFG-DEV-6). Every
`snapshotBackupTiming` ms, at least 1000 (`Notepad_plus.cpp:8986-8999`, read again at each turn),
and at quit, it takes, on the main thread, the text
and format of every document an editor shows in any window (`has_unsaved_edits()`, so a
read-only buffer's edits count), and writes on a background thread: a new name is reserved with
an exclusive rename at 0600 (SES-EX-1). `backup/` is opened once a run, made or set to 0700
then (MAC-REST-1), and its descriptor is held: every payload write, removal and listing is
relative to it, so a folder put at `backup` mid-run receives nothing. Residual (threat model O1,
docs/spec/01-architecture.md): a process of the same user that renames `backup/` mid-run leaves
`session.xml` naming payloads under the old path; it can already rewrite the session itself.
Every read, write, removal and permission change of `backup/` and `session.xml` goes through
the settings door (`safe_save::settings::Root`, 03-editing.md), never by path, so a link there
is refused and never written through. A moment that finds the previous one still writing is skipped.
A payload is the document's own bytes (SES-SNAP-1), except a code page
document's, which is its text as UTF-8 (config.md CFG-DEV-10), and its entry records the
document's mode and EOL mode in `tesseraFormat` (config.md CFG-DEV-12), and its `encoding` the
code page the payload was written for, not the document's now: a format change alone writes a
new payload and the session, and restore gives the format back. A payload that left the session
(its document clean again, or replaced by one in a new format) is removed only after a session
that no longer names it is published, so a crash at any point restores from a session whose
payloads are all there and in the formats it records. A replaced payload also stays while the
corruption backup (SES-EX-2) names it, so a launch that falls back to the backup restores that
draft; a clean document's goes as soon as `session.xml` no longer names it, as Notepad++ deletes
it (`Buffer.cpp:1413-1425`), since the backup's draft would be stale over the saved file
(`a_retired_payload_the_backup_session_names_stays`). Quit removes the payloads its session no
longer names. An untitled document in both views is one document after a restore: its entries
name one payload, and the second is its clone (`a_cloned_untitled_draft_restores_as_one_document`).
A crash leaves the payloads retired since the last publication in `backup/`, as Notepad++ can. A publication that fails is retried at
the next moment, though no document changed (`a_format_change_keeps_the_named_payload_until_published`,
`a_failed_publication_is_retried`, `a_session_entry_names_its_payloads_code_page`). A snapshot
dropped unfinished, the timer stopped under it, frees the next one, and the timer runs each
snapshot on its own task (`a_snapshot_dropped_unfinished_never_blocks_the_quit`). A payload that would not read back
as the document's text is not written, and quit then asks about that document
(`a_code_page_document_snapshots_and_restores_every_character`,
`quit_asks_about_a_document_its_payload_would_not_give_back`). When a payload was created or deleted, `session.xml` is rewritten after the payloads are on
disk, through SES-EX-2's step 1 and the door. The rebuilt session names each window's first
pane the main view and any other the sub view. Its entries carry no origin, so per-entry
unknown XML is dropped (open: launch restore does not pass origins through). The settings
folder is `~/Library/Application Support/Tessera/`, or the `npp` folder of a throwaway
`TESSERA_DATA_DIR`. Tests: `crates/npp_core/tests/snapshot.rs` and `lifecycle::tests`
(`first_payload_rewrites_session`, `clean_again_deletes_payload`,
`read_only_document_with_edits_is_snapshotted`, `backup_is_0700_files_0600`,
`ses_06_payload_bytes_per_unimode`, `snapshots_are_off_by_default`).

## Fixtures to capture (M2)

`SES-01` a two-view session with a clone, bookmarks, folds and a renamed untitled tab;
`SES-02` crash with two dirty buffers, relaunch; `SES-03` original changed on disk after the crash;
`SES-04` corrupt `session.xml` with a valid backup; `SES-05` FILETIME conversion at 1601, 1970,
2038 and 2100 boundaries; `SES-06` payload bytes for each UniMode.
