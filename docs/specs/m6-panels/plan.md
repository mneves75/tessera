# M6 plan: the panels

Written by the M6 executor on 2026-11-17 against Notepad++ v8.9.9 and Zed v1.28.1 (`e8bc16a`), on
`feat/m6-panels` from `d82a7e1` (feat/m1-encodings: `Documents::global`, `format_of`,
`apply_view_edits`). Notepad++ paths are under `PowerEditor/`. Exit (15-roadmap): parser fixtures
per functionList file.

## Findings that shape the work

1. **The parser runs on Notepad++'s own regex wrapper.** Every functionList search is
   `SCI_SEARCHINTARGET` with `SCFIND_REGEXP | SCFIND_POSIX | SCFIND_REGEXP_DOTMATCHESNL` and no
   `SCFIND_MATCHCASE` (`src/WinControls/FunctionList/functionParser.cpp:397`, `:476`, `:540`, `:591`,
   `:636`): case-insensitive, `.` matches newlines, no empty matches. M3's `npp_regex` (Boost 1.92
   through `BoostRegExSearch.cxx`, ADR 0013) is that wrapper. It lives on `feat/m3-search`, not on
   this base: ticket 1 copies `crates/npp_regex` from `feat/m3-search` at `ba07104` unchanged, with
   its ledger rows, so the two branches add identical files.
2. **Attribute text is raw.** `loadFileFunctionParser` loads with `parse_cdata | parse_escapes |
   parse_eol` (`src/NppXml.h:89-91`): no `parse_wconv_attribute`, so newlines and tabs inside a
   `mainExpr` survive, and the many `(?x)` rules with `#` comments depend on them. `roxmltree`
   (in the lock) normalizes attribute whitespace as the XML spec says, which would comment out the
   rest of those rules; `quick-xml` 0.41 (in the lock and the offline cache) returns the raw value.
   Line ends are normalized to LF first, as `parse_eol` does.
3. **Names are cut at 1023 bytes.** `getGenericText` copies into a 1024-byte buffer with
   `strncpy_s(…, _TRUNCATE)` (`src/ScintillaComponent/ScintillaEditView.cpp:2733-2738`,
   `functionParser.cpp:420-421`, `:495-496`), so a name ends at 1023 bytes or its first NUL.
4. **Quirks kept as data.** A match that ends exactly at its range's end is dropped
   (`functionParser.cpp:412-413`, `:616-617`, `:651-652`); inverted zones lose one byte on each side
   of a comment (`:671-697`); the mix parser runs `classParse` again inside each class zone
   (`:730-734`).
5. **The parser is chosen by language, not extension.** `getParser` reads the `LangType` and, for
   a UDL, its name (`functionParser.cpp:306-380`); without an `overrideMap.xml` entry the file is
   `<lexer name>.xml` (`:168-180`). Tessera's buffers carry a Zed language; the panel maps a Zed
   language or, failing that, the file's extension to Notepad++'s `LangType` through a table cited
   to `langs.model.xml` for the languages that ship a parser.
6. **Zed v1.28.1 has a minimap** (`editor_settings.rs:33`, `minimap.show`), so Document Map is a
   setting toggle, not a new view.
7. **Zed's project panel exists** (`crates/project_panel`) but Tessera does not depend on it yet;
   ticket 4 adds it at the pinned tag.

## Tickets (one commit series each)

| # | Ticket | Seam | Done when |
|---|---|---|---|
| 1 | Function List | `npp_core::function_list` (pure: XML rules, the three parsers, the tree, sort and filter); `crates/tessera/src/panels/function_list.rs` (a Zed `Panel` reading the active buffer's text) | 47 shipped XMLs each have a fixture; IDM_VIEW_FUNC_LIST performed |
| 2 | Document List | `panels/document_list.rs` over the workspace's panes and items | IDM_VIEW_DOCLIST performed; click switches, context menu closes |
| 3 | Document Map | `minimap.show` toggled through Tessera's settings; ledger row | IDM_VIEW_DOC_MAP performed |
| 4 | Folder as Workspace | Zed's `project_panel`; worktrees added and removed; the folder list in `session.xml`'s `<FileBrowser>` (M2's writer when merged) | IDM_VIEW_FILEBROWSER, IDM_FILE_OPENFOLDERASWORKSPACE performed; no new side effect beyond ADR 0011 |
| 5 | Projects 1–3 | `npp_core::project` (the `.workspace` XML), write through `safe_save`; `panels/project.rs` | the six panel commands performed; `02-formats/project.md` |
| 6 | Clipboard History | `panels/clipboard_history.rs`; copies Tessera performs plus the pasteboard on copy events | IDM_EDIT_CLIPBOARDHISTORY_PANEL performed |
| 7 | Character Panel | `npp_core::char_panel` (256 rows in a code page, HTML names) and its panel | IDM_EDIT_CHAR_PANEL performed |
| 8 | Exit | coverage regenerated, `07-panels.md`, `./init.sh` | green |

## Red-team

- **Fixtures written from the rules can be wrong.** A failing fixture is reread against the rule
  before either side changes; an expectation is never copied from Tessera's output. Where a rule's
  behavior is unclear, the fixture keeps to inputs the rule plainly matches.
- **Two copies of `npp_regex`.** If M3 changes the crate after `ba07104`, the merge conflicts on
  those files only; the owner takes M3's side.
- **Panels read text, never write it,** except the inserts (Clipboard History, Character Panel),
  which go through the editor as edits, so undo and `safe_save` stay the only paths.
- **Folder as Workspace starts Zed's worktree scanner** on a user folder: a file watcher and, with
  git integration off in `TESSERA_SETTINGS`, no `git`. That is checked, not assumed.
- **Scope.** Eight tickets will not fit one session; each stops at a clean commit and the report
  names what is left.
