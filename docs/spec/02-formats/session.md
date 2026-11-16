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
<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
  <Session activeView="0">
    <mainView activeIndex="0">
      <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0"
            offset="0" wrapCount="1" lang="C++" encoding="-1" userReadOnly="no"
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
      <root foldername="C:\src"><expanded path="C:\src\lib" /></root>
    </FileBrowser>
  </Session>
</NotepadPlus>
```

Attribute order above is the writer's order (`Parameters.cpp:4868–4911`); Tessera writes the same
order so files diff cleanly against Notepad++'s.

| Attribute | Meaning | Rule |
|---|---|---|
| `activeView` | 0 main, 1 sub | |
| `activeIndex` | active tab of that view | |
| `firstVisibleLine`, `xOffset`, `scrollWidth`, `wrapCount` | per-view scroll state | restored on the view, not the buffer |
| `startPos`, `endPos`, `selMode`, `offset` | selection in **byte** positions; `selMode` is Scintilla's `SC_SEL_*` | |
| `lang` | the Language menu's **text** for the language (`C++`, `Shell`, `None (Normal Text)`; `getLangFromMenu`, `Notepad_plus.cpp:7387–7404`), the UDL name for UDLs; not the `langs.xml` name | read back through the menu; an unknown value restores plain text and is kept ([langs.md](langs.md), "Names of a language", LANG-SESSION-1) |
| `encoding` | code page, `-1` = none (UniMode is re-detected on load) | |
| `userReadOnly` | written as `isUserReadOnly && !isMonitoring` (`Parameters.cpp:4874`): the user's flag only, never the file's own read-only attribute | a file in tail -f mode does not persist as read-only; restore sets the user flag, and the file's flag still applies |
| `filename` | full path, or the untitled name (`new 1`) | Windows paths kept verbatim when unresolvable ([windows-mapping.md](../windows-mapping.md)) |
| `backupFilePath` | snapshot payload path, empty when clean | |
| `originalFileLastModifTimestamp` / `…High` | FILETIME low/high 32 bits (100 ns since 1601-01-01 UTC) | converted to and from `Date`; fixture covers rounding |
| `tabColourId` | -1 none, 0–4 tab colours 1–5 | |
| `RTL`, `tabPinned` | yes/no | |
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
  `Buffer.cpp:1414–1426`.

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
next rewrite's unknown XML.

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

## Fixtures to capture (M2)

`SES-01` a two-view session with a clone, bookmarks, folds and a renamed untitled tab;
`SES-02` crash with two dirty buffers, relaunch; `SES-03` original changed on disk after the crash;
`SES-04` corrupt `session.xml` with a valid backup; `SES-05` FILETIME conversion at 1601, 1970,
2038 and 2100 boundaries; `SES-06` payload bytes for each UniMode.
