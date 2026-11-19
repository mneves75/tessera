# M7 plan: Preferences, `config.xml` and localization

Executor seat (Opus 5.5), 2026-11-17, on `feat/m7-preferences` from `feat/m4-languages`
(`21326cf`), which carries the settings door (`safe_save::settings`). Upstream is Notepad++
v8.9.9 (`P/` = `PowerEditor/src/`).

## Objective and acceptance

- Every `config.xml` field of v8.9.9 is read and written at its layout: the GUIConfigs Notepad++
  writes (`P/Parameters.cpp:7624-8298`), `<FindHistory>` (`:8306-8538`), `<History>`
  (`:5532-5644`) and `<ProjectPanels>` (`:5646-5727`).
- Unknown elements and attributes round-trip; a property test proves read, write, read is stable.
- `config.xml` is read and written only through `safe_save::settings::Root`.
- The honored fields change Tessera's behavior, each with a test; the rest are listed in
  `docs/spec/02-formats/config.md` as kept with no effect, with the reason.
- Preferences dialog (IDM_SETTING_PREFERENCE) and nativeLang localization.
- `./init.sh` green, command coverage regenerated, chapters 08 and 13 written.

## Findings that shape the work

- **No `config.model.xml` ships at v8.9.9.** `load()` copies `config.model.xml` from the program
  folder when `config.xml` is missing (`P/Parameters.cpp:1500-1504`), but the tag has no such
  file (searched the whole tree); the installer writes none either. A fresh Notepad++ starts from
  `NppGUI`'s member defaults (`P/Parameters.h`) and writes `config.xml` at exit. The fixture is
  therefore the layout the writer's own comments document (`// <GUIConfig name=…>` above each
  block of `createXmlTreeFromGUIParams`), assembled into `tests/fixtures/config/v899-layout.xml`,
  and a captured v8.9.9 `config.xml` is an open question for the oracle (14-conformance).
- **A broken file shows nothing in Notepad++.** On a parse failure `load()` creates an empty
  declaration and keeps the defaults (`:1508-1513`); the exit write then replaces the user's file
  with defaults. Tessera shows a notice (deviation: the spec asks for one) and does not write over
  a file it could not read until the user changes a preference, so a broken file is never
  destroyed silently.
- **Notepad++ rewrites `<GUIConfigs>` from its model** (deletes the old element, `:7660-7666`),
  so an unknown `<GUIConfig>` or attribute is lost there. Tessera writes the same elements in the
  same order, then appends each known entry's unknown attributes and children, then the unknown
  entries, so a later Notepad++'s fields survive Tessera (the 00-overview round-trip rule).
- **Reader rules are a small set of kinds** (`:716-805`): `getBoolAttribute` (exact `yes`/`no`,
  anything else keeps the default), `getBoolChildTextNode` (same on the first child's text, with
  `yes`/`no` or `show`/`hide`), `getRangeDefaultAttribute` (out of range keeps the default),
  `getRangeClampAttribute` (clamped), pugixml's `intAttribute` (a non-number keeps the default).
  An absent attribute keeps the default; a repeated `<GUIConfig>` overrides the earlier one.

## Chosen approach

`npp_core::formats::config` holds one static table of fields, one row per (entry, attribute or
text): its kind, default, range and the reader's and writer's `path:line`. The model is the table's
values; reading applies each row's kind, writing emits rows in the writer's order. Entries with
logic beyond one field (Auto-detection's bit flags, UserDefineDlg's two bits, `noUpdate`'s
inversion, `largeFileRestriction`'s MB, `ScintillaPrimaryView`, DockingManager, the
`UserDefinePair` children of `auto-insert`) get a hand-written reader and writer beside the table.
The table also generates the field rows of `02-formats/config.md`, and a test fails when the doc
is stale.

Rejected: a hand-typed `NppGUI` struct with ~280 fields (what Notepad++ does). It doubles every
field into a struct member, a reader line and a writer line, and the doc table cannot be checked
against it. Rejected too: patching the read tree in place, as for `langs.xml`. Notepad++
normalizes on write (a bad value becomes the default), and a patched tree would keep the bad
value, so Tessera's file would differ from Notepad++'s for the same model.

## Tickets

| # | Ticket | Seam | Done when |
|---|---|---|---|
| 1 | Format: GUIConfigs, FindHistory, History, ProjectPanels; unknowns kept; bounded | `npp_core::formats::config` | fixture round-trips; property test; every row read and written |
| 2 | `02-formats/config.md`, one row per field, generated and checked | table → doc | stale-doc test |
| 3 | IO through the door; broken-file notice; no silent overwrite | `crates/tessera/src/preferences.rs` | door-only test; broken-file test |
| 4 | Apply honored fields (tab, EOL/encoding for new, auto-indent, margin, wrap, caret, backup, recent files, snapshot, auto-completion, delimiter, MISC) to Zed settings | `preferences.rs` → `SettingsStore` | one test per field |
| 5 | Preferences window (GPUI), Notepad++'s page list, disabled controls with a tooltip; Settings menu items | `crates/tessera/src/preferences_dialog.rs`, `menus.rs` | IDM_SETTING_PREFERENCE performed |
| 6 | nativeLang loading (menus, dialogs, messages) and runtime switch | `npp_core::formats::native_lang`, `menus.rs` | en, pt-BR, fr fixtures |
| 7 | Exit: coverage, 08-preferences.md, 13-a11y-l10n.md, `./init.sh` | docs | green |

Order: 1, 2, 3 first (the exit criterion), then 4, 5, 6, 7.

## Red-team

- **Losing the user's file.** A parse failure followed by an exit write is Notepad++'s data loss.
  Ticket 3 refuses that write; test it.
- **Network.** `noUpdate` and the auto-updater fields are kept and never acted on: Tessera has no
  updater (00-overview, out of scope). `searchEngine` only builds a URL when the user runs
  "Search on Internet", which stays the user's request.
- **HMAC.** `shortcutsXmlHMAC` must survive byte-exact: M5's `shortcuts.xml` integrity check reads
  it. It is a string row written only when not empty (`:8191-8196`).
- **Huge or hostile input.** The same caps as the other formats (`MAX_FILE_BYTES`, depth,
  attributes, nodes); a find history longer than Notepad++'s bounds is cut where its reader cuts.
- **Two writers.** Tessera writes `config.xml` from one place (the preferences store) so a
  dialog change and the exit history write never interleave.
- **Order dependence.** A repeated `<GUIConfig>` is read last-wins, as the loop does; the writer
  writes one. The property test generates repeats.
- **Locale.** Integers are written with pugixml's `%d`/`%u`, never a locale formatter.

## Status (2026-11-19)

Tickets 1–7 done on `feat/m7-preferences`. Ticket 6 ships three localization files (English,
French, Brazilian Portuguese; L10N-DEV-1) and relabels the menus and the Preferences dialog; the
disabled Preferences controls carry Notepad++'s own labels from the file (PREF-CTRL-2).

Open, each kept in `config.xml` with its reason in 02-formats/config.md:

- **Backup and auto-save snapshots** (`Backup`): needs a periodic snapshot writer through
  `safe_save` and a restore path; Tessera writes none.
- **Recent files** (`History`): read and written, but File > Recent Files is not built from it.
- **Session restore** (`RememberLastSession`, `KeepSessionAbsentFileEntries`): Tessera restores
  no session (AGENTS.md); applying it needs an owner decision on that rule.
- **Delimiter** (`delimiterSelection`, `wordCharList`): Zed's Select Around Delimiters takes
  brackets only, and its word characters are per language.
- **MISC**: the remaining fields are Windows-only or wait on features (Ctrl+Tab switcher,
  document peeker, auto-detection modes).
- **Message boxes**: `<MessageBox>` strings are read; Tessera shows none of Notepad++'s yet.
- A captured v8.9.9 `config.xml` for the conformance oracle (14-conformance).
