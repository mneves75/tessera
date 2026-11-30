# 02 — `langs.xml` (M4a: read path)

Owner of the format in Notepad++ v8.9.9: `NppParameters::feedKeyWordsParameters`
(`Parameters.cpp:5982–6034`, reader). The language of a file is decided by `Buffer::setFileName`
(`Buffer.cpp:281–345`), `NppParameters::getLangFromExt` (`Parameters.cpp:4457–4480`) and
`FileManager::detectLanguageFromTextBeginning` (`Buffer.cpp:1947–2040`). The lexer setup that
consumes the result is in [stylers.md](stylers.md). How the code reaches Tessera is
[ADR 0009](../../adr/0009-languages-and-styles-extract.md). Every rule below is unverified until
its fixture exists ([14-conformance.md](../14-conformance.md)).

Scope of M4a: Tessera reads the pristine `langs.model.xml` shipped in the app bundle. A user's
`<settings>/langs.xml`, the model-to-user merge and any write are M4.

## Schema (as v8.9.9 ships it)

```xml
<NotepadPlus modelDate="20261005">
  <Languages>
    <Language name="normal" ext="txt"/>
    <Language name="python" ext="py pyw pyx pxd pxi pyi" commentLine="#" tabSettings="132">
      <Keywords name="instre1">and as assert …</Keywords>
      <Keywords name="type1">…</Keywords>
    </Language>
  </Languages>
</NotepadPlus>
```

The model has 96 `<Language>` elements.

| Attribute | Meaning | Rule |
|---|---|---|
| `name` | language name; resolved to a `LangType` by `getLangIDFromStr` (`Parameters.cpp:5765`) against `_langNameInfoArray` (`ScintillaEditView.cpp:99–204`) | a `<Language>` without `name` is skipped (`:5994–5995`) |
| `ext` | extensions, separated by spaces, without the dot | default `""` |
| `commentLine`, `commentStart`, `commentEnd` | comment markers for the comment commands (M5) | default `""`; read and kept, unused until M5 |
| `tabSettings` | per-language tab override | default −1. Low 7 bits are the tab size, bit `0x80` means spaces instead of tabs; ignored when −1 or when the size bits are 0 (`Parameters.h:997–1005`). The model sets it for `python` and `yaml` only (132: four spaces) |
| `backspaceUnindent` | Backspace removes one indent level | boolean, default false |

`<Keywords name="…">` holds one keyword list as text.

- LANG-KW-1. The list name maps to an index through `getKwClassFromName`
  (`Parameters.cpp:675–697`): `instre1` 0, `instre2` 1, `type1`…`type7` 2…8,
  `substyle1`…`substyle8` 9…16, and a single digit `0`…`8` is that index. Any other name is −1.
- LANG-KW-2. A list is stored only when its text is not empty and its index is within
  0…`KEYWORDSET_MAX` (`Parameters.cpp:6025–6028`).
- LANG-KW-3. At most `NB_LANG` = 100 languages are read; later ones are ignored
  (`Parameters.cpp:5992`, `Parameters.h:1363`).
- LANG-KW-4. An index is a slot in the language's word table, not a Scintilla keyword-set number.
  The lexer setup decides which set each slot goes to ([stylers.md](stylers.md), STYLE-LEX-3).

## Which language a file gets

- LANG-EXT-1. The extension is what `PathFindExtension` finds: the text after the last dot of the
  path, discarded when a space or a path separator (`/` or `\`) appears anywhere after that dot
  (Wine 10.0 `PathFindExtensionW`, as the archived extract `BufferLanguage.cpp:18-46`), so
  `a.py b` has none. A user-defined
  language that claims it wins (`Buffer.cpp:313–329`); user-defined languages are M4, so this
  step finds nothing in M4a.
- LANG-EXT-2. Otherwise `getLangFromExt` (`Parameters.cpp:4457–4480`) checks, in order:
  1. each lexer's user extension list (the `ext` attribute of `<LexerType>` in the styles file),
     in the styles file's sorted order;
  2. each language's `ext` list, scanning the languages **from last to first**, so a later
     `<Language>` wins a duplicated extension.
- LANG-EXT-3. List matching is `isInList` (`Common.cpp:324–359`): words are separated by spaces
  (a run of spaces is one separator), comparison ignores case (`_wcsicmp` in the "C" locale, so
  only A–Z fold), and a word of 64 or more UTF-16 units stops the search with "not found"; words
  before it still match. A `<LexerType>` user extension that matches returns that lexer's
  language at once, plain text when its name is no language, without scanning `langs.xml`.
- LANG-NAME-1. When the result is still plain text, exact file names are tried, ignoring case
  (`Buffer.cpp:332–343`): `makefile`, `GNUmakefile` → Makefile; `CmakeLists.txt` → CMake;
  `SConstruct`, `SConscript`, `wscript` → Python; `Rakefile`, `Vagrantfile` → Ruby; `crontab`,
  `PKGBUILD`, `APKBUILD` → Bash.
- LANG-HEAD-1. When the result is still plain text, the start of the content decides
  (`Buffer.cpp:1947–2040`; called on load at `:2278` and on save at `:1718`). The exact skipping
  of a BOM and leading whitespace, the length examined, and the shebang table are the extracted
  function's; the first-line table is, in order: `<?xml` → XML, `<?php` → PHP, `<html` → HTML,
  `<!DOCTYPE html` → HTML, `<?` → PHP, each only at position 0 of the examined text. A shebang
  line that names none of the known interpreters stays plain text.
  The examined text is bounded by what upstream hands the function. On load it is the first
  block read from the file, before any conversion: `blockSize` is 128 KiB + 4 bytes
  (`Buffer.cpp:56`), the first `fread` fills it (`:2239`) and the block goes to the function as
  read (`:2278`), so a signature after leading whitespace is found anywhere inside those
  131,076 bytes and never after them. On save it is the whole document
  (`SCI_GETCHARACTERPOINTER` and the document length, `:1583–1584`, passed at `:1718`).
- LANG-USER-1. A language the user picked from the menu is not replaced by these rules
  (`_hasLangBeenSetFromMenu`, `Buffer.cpp:349`). A language restored from `session.xml` counts
  as picked. In the app the registry keeps the flag beside the language: a menu pick sets it,
  a reload keeps it, and a rename or Save As (Zed's `FileHandleChanged`) applies `lang_on_rename`
  (`Buffer.cpp:347-357`), so a picked language survives a new name. A new file handle with the
  same path, as a change of timestamp outside Tessera gives, decides nothing again: `setFileName`
  only updates the timestamp then (`Buffer.cpp:283-288`). Every save applies
  `lang_on_save` (`Buffer.cpp:1712-1724`), which refines Normal Text from the document, picked
  or not. Restoring from `session.xml` arrives with sessions.

- LANG-LOAD-1. In the app (`crates/tessera/src/highlight.rs`, M4 ticket 4) a document's language
  is kept in the per-buffer registry (ADR 0017). A file Zed opens takes LANG-EXT-1..3 and
  LANG-NAME-1 from its path, against the shipped `langs.xml` and the styles file in use; a new
  document is Normal Text. When the path gives Normal Text, the document keeps the language
  LANG-HEAD-1 found in the file's raw first block, sniffed in the registry's read before
  decoding (`Buffer.cpp:2239`, `:2275-2279`, then `:1067-1068`): a UTF-16 file's `<?xml` is
  `3C 00 3F 00` on disk and stays Normal Text, as upstream. The large-file and "detect language
  from content" settings that gate the sniff (`:2275`) arrive with `config.xml`. A reload keeps
  the language: `FileManager::reloadBuffer` hands the
  buffer's language to `loadFileData` and never sets it (`Buffer.cpp:1088-1141`, `:1097`).
  A Language-menu pick (LANG-MENU-1) sets the document's language and repaints it. Every
  language change sets Zed's language to the mapped built-in grammar, or Plain Text, for
  brackets, indentation and outline (ADR 0017), and Zed's own detection on a new path or a
  registry change (`lsp_store.rs:5138`, `:5506-5572`) is answered on `LanguageChanged` by
  setting the mapping back. A file is mapped at open too: Zed reads only the path and the first
  physical line, and when they name nothing it emits `LanguageDetected`, not `LanguageChanged`
  (`lsp_store.rs:5700`); "User-Defined" and the UDL items stay disabled until ticket 8.

## The Language menu (`npp_core::lang_menu`, M4 ticket 4)

- LANG-MENU-1. A Language-menu command sets the language `menuID2LangType` gives
  (`Notepad_plus.cpp:4153–4352`): `IDM_LANG_X` sets `L_X`, except `IDM_LANG_JS`, which sets
  `L_JAVASCRIPT`. "User-Defined" (`IDM_LANG_USER`) sets `L_USER` with no UDL name. The pick counts
  as made from the menu (LANG-USER-1, `NppCommands.cpp:4010–4015`). Tessera has no external
  lexers, so `IDM_LANG_EXTERNAL` items do not exist.
- LANG-MENU-2. The UDLs are items `IDM_LANG_USER + 1 + i`, in load order (`Notepad_plus.cpp:674`).
  One sets `L_USER` with that UDL's name, but only below `IDM_LANG_USER_LIMIT`
  (`NppCommands.cpp:4312`): the 30th UDL's item, 46210, does nothing in Notepad++, and Tessera keeps
  that.
  The items come before "User-Defined", the menu's last item (`udlpos`,
  `Notepad_plus.cpp:668–675`). A UDL item does not mark the language as picked from the menu
  (`NppCommands.cpp:4312–4320` calls `setLangType` directly); "User-Defined" (`IDM_LANG_USER`,
  `:4008–4022`) does, with no UDL name.
- LANG-MENU-3. The checked item is `langTypeToCommandID` (`Parameters.cpp:8548–8760`): `L_X` to
  `IDM_LANG_X`, `L_JS_EMBEDDED` and `L_JAVASCRIPT` both to `IDM_LANG_JS`, and none for
  `L_SEARCHRESULT`. For `L_USER` with a UDL name, it is the UDL item whose label equals that name,
  case-sensitive (`lstrcmp`), searched up to `IDM_LANG_USER_LIMIT` inclusive; with no match,
  "User-Defined" (`checkLangsMenu`, `Notepad_plus.cpp:2978–3009`).
- LANG-MENU-4. The status bar shows the language's long name, then, for a UDL, ` - ` and its name
  (`getLangDesc`, `:3010–3036`).
- LANG-MENU-5. `config.xml`'s `langsExcluded` shapes the menu. Each of `gr0`..`gr12` holds eight
  `LangType`s as bits, low bit first, in `LangType` order (`Parameters.cpp:6577-6710`); an excluded
  language's item is removed (`Notepad_plus.cpp:637-647`). `langMenuCompact` (default `yes`,
  `Parameters.h:813`) keeps the menu with letter submenus, else the flat one
  (`Notepad_plus.cpp:279-281`); compact, a letter submenu the exclusions empty is removed too
  (`:650-660`). Tessera applies both when the menu bar is next set, where Notepad++ applies
  `langMenuCompact` at the next launch (`preferenceDlg.cpp:4846-4855`). Preferences' Language page
  writes `langMenuCompact`; its two language lists are not in the dialog yet, so exclusions are
  set in `config.xml` (`menus::language_shape`, test `language_menu_follows_langs_excluded`).

In the app (`highlight::LanguageStatus`) the status item replaces Zed's language selector, which
is removed, and keeps LANG-MENU-3's check on the active document's item. GPUI checks menu items
only when the menus are set (`gpui_macos/src/platform.rs:427`), so every language change and
every activation of a document or a window sets the menu bar again, from the active window, as
Zed does after a keymap change (`zed/src/zed.rs:2326`).

## Names of a language

A language has four names, and they are not interchangeable:

| Name | Example | Used for |
|---|---|---|
| `langs.xml` name (`_langName`) | `cpp`, `normal` | the key of a `<Language>` and of a `<LexerType>` |
| short name (`_shortName`) | `C++`, `Normal text` | `getLangDesc(…, true)` (`Notepad_plus.cpp:3025`): the UDL save filter, `NPPM_GETLANGUAGENAME` |
| long name (`_longName`) | `C++ source file` | the status bar (`setLangStatus`, `:3253–3256`, `getLangDesc`'s default `getName = false`, `Notepad_plus.h:534`), file-type descriptions |
| Language menu text | `C++`, `None (Normal Text)` | the `lang` attribute of `session.xml` (`Notepad_plus::getLangFromMenu`, `Notepad_plus.cpp:7387–7404`, read back by `getLangFromMenuName`, `:7360`) |

The menu text comes from `Notepad_plus.rc` through `NppParameters::langTypeToCommandID`
(`Parameters.cpp:8548-8805`). A stored text is read back by finding the menu item with exactly that
text (`getLangFromMenuName`) and mapping its command to a language (`menuID2LangType`,
`Notepad_plus.cpp:4153-4357`), as the main view's restore does (`NppIO.cpp:2573-2590`). Tessera
extracts all three (M4a T3, `tools/gen_lexer_goldens/oracle/editview/LanguageMenu.cpp`); the English menu texts
are generated from the vendored `Notepad_plus.rc` by `tools/gen-language-menu.swift` (later
`archive/swift/tools/`, removed in 0.6.0; see tag `v0.5.0`); the Rust app's menu table comes from `tools/gen_menu.py`. The .rc has
two Language menus, and Notepad++ keeps the compact one (letters as submenus): `_isLangMenuCompact`
defaults to true (`Parameters.h:813`) and the other is removed (`Notepad_plus.cpp:279-281`). Until M7
reads Notepad++'s translations, the menu is always the English one.

Two languages do not round-trip, as in Notepad++: `javascript` (`L_JS_EMBEDDED`) shares the
*JavaScript* item with `javascript.js` (`Parameters.cpp:8567-8569`) and reads back as
`javascript.js`, and `searchResult` has no menu item (`Parameters.cpp:8791-8792`), so its text is
empty and reads back as plain text.

**LANG-SESSION-1 (Tessera deviation, data safety; decided in the T3 brief, 2026-11-11).** A stored `lang` that does not read back as the
language it restored (a text no menu item has, a user-defined language's name, *User-Defined*)
restores plain text, and the buffer keeps the stored text: the next session write stores it
unchanged as long as the buffer's language has not changed since. Notepad++ would write *None
(Normal Text)* instead; Tessera keeps the value so a session shared with Notepad++ loses nothing
that Tessera cannot read yet.

## Writing (M4)

Notepad++ writes `langs.xml` only through `insertTabInfo` (`Parameters.cpp:8943–8981`): it sets
`tabSettings` (`Lang::getTabInfo`, `Parameters.h:1023–1027`) and `backspaceUnindent` (`yes`/`no`)
on the language and saves the loaded document with pugixml (`NppXml.h:47–48`). Tessera does the
same for each language whose tab settings differ from the file's (`npp_core::formats::langs`), so
an unchanged model sets no attribute. The save layout is chapter [stylers.md](stylers.md)'s
*Writing*, and its reader deviations STYLE-READ-4 to STYLE-READ-6 (bounds, character references,
undeclared namespace prefixes) apply to `langs.xml` too.

- LANG-WRITE-VALID. What Tessera writes validates against Notepad++'s own schema, `Test/xmlValidator/langs.xsd` (the check `validator_xml.py` runs in Notepad++'s CI): `langs.model.xml`, read and written by Tessera, pass `tessera_s_written_stylers_and_langs_validate` (XML-VALID-1, `crates/npp_core/tests/xml_validity.rs`). No XSD crate is in Cargo.lock, so the test reads the subset of XSD the schema uses from the file itself and refuses any other construct; Notepad++'s own files validating is its control. Run with `TESSERA_NPP_ORACLE=<npp clone>`.

- MODEL-RT-1. `langs.model.xml`, read and written by Tessera from the Notepad++ clone, is semantically identical to the input (same elements, attributes, text and comments, layout aside) with no rewrite, and a fixed point of the writer: `shipped_model_files_round_trip` (`crates/npp_core/tests/model_round_trips.rs`, run with `TESSERA_NPP_ORACLE=<npp clone>`). Bytes differ because Notepad++'s own save reformats.

## macOS adaptation

- The file is found in the app bundle, not in `%APPDATA%`. `<settings>/langs.xml` is read from M4.
- File names compare without case on Windows; Tessera keeps `_wcsicmp` semantics for LANG-EXT-3
  and LANG-NAME-1 so the same file gets the same language on both systems, even on a
  case-sensitive volume.

## Edge cases

- Blank: an empty or unreadable file yields no languages; every file is plain text and the app
  still opens.
- Malformed: XML that does not parse yields no languages, with one logged error; a `<Language>`
  with an unknown `name` resolves to plain text (`getLangIDFromStr` falls back to `L_TEXT`).
- Huge: a keyword list of any length is passed through unchanged; the 100-language cap is
  LANG-KW-3.

## Fixtures (M4a)

`LANG-01` every `<Language>` in `langs.model.xml` resolves to a lexer id the engine can create;
`LANG-02` extension lookup, including a duplicated extension resolved by reverse order and a
63- and 64-character word in a list; `LANG-03` the exact-name table in mixed case; `LANG-04` each
first-line pattern at position 0 and at position 1; `LANG-05` `tabSettings` 132, −1 and 128.
