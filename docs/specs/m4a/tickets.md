# M4a tickets — colours for every language

Normative text: [langs.md](../../spec/02-formats/langs.md), [stylers.md](../../spec/02-formats/stylers.md),
[ADR 0009](../../adr/0009-languages-and-styles-extract.md). These tickets say what each dispatch
builds and how it is accepted. This file is deleted in the commit that finishes M4a.

Three tickets, in order. T1 leaves the app exactly as it is; T2 switches the app over; T3 gives
`session.xml` Notepad++'s own language names. One writer in the tree at a time.

## T1 — The extract and its bridge (NppCore only)

Build, with no change to `Sources/EditorKit` or `Sources/Tessera`:

1. **Pristine inputs.** `langs.model.xml`, `stylers.model.xml` and `themes/DarkModeDefault.xml`
   copied byte-identical from `.scratch/upstream/npp/PowerEditor/{src,installer/themes}` into
   `Sources/NppCore/upstream/models/`, excluded from compilation in `Package.swift`, hashed in the
   NppCore section of `upstream.lock` (expected SHA-256: `fb2a98a1…a671`, `58fae88e…a536`,
   `85c22263…3632`; recompute, do not copy these prefixes), with ledger rows.
2. **The extract**, in `Sources/NppCore/editview/`, following `Sources/NppCore/session/` as the
   precedent (header comment naming the upstream ranges; one `// upstream <file>:<line>: <what
   changed>` marker per change; one ledger row per extracted range):
   - readers: `getKwClassFromName`, `feedKeyWordsParameters`, `feedStylerArray`,
     `LexerStylerArray::addLexerStyler`, `StyleArray::addStyler`, `hexStrVal`, the `Lang`,
     `Style`, `StyleArray`, `LexerStyler`, `LexerStylerArray` and `GlobalOverride` types;
   - language choice: `getLangFromExt`, `getLangIDFromStr`, `isInList`, the exact-name block of
     `Buffer::setFileName` (`Buffer.cpp:332–343`), `detectLanguageFromTextBeginning`;
   - the language table `_langNameInfoArray` and the `LangType` enum;
   - lexer setup: `defineDocType`, `setLexer`, `makeStyle`, `setStyle`, `setSpecialStyle`,
     `setSpecialIndicator`, `setKeywords`, `concatToBuildKeywordList`, `populateSubStyleKeywords`,
     `setLexerFromLangID`, the thirteen language functions at `ScintillaEditView.cpp:971–1507`
     except the two left out below, the inline wrappers at `ScintillaEditView.h:757–1116`,
     `setTabSettings`, `performGlobalStyles`, `getFoldColor`, `defineMarker`, and
     `updateLineNumberWidth`.
   - Left out, each with a marker comment naming its lines: `setUserLexer`, `setExternalLexer`,
     the search-result lexer, the `.nfo` reload in the `L_ASCII` case, `isCJK` code-page
     switching (documents are always UTF-8, ADR 0006), the model-to-user merge.
   - One compat `ScintillaEditView` whose `execute` sends each message through the host protocol,
     and one compat `NppParameters` holding the parsed arrays and the `ScintillaViewParams`/
     `NppGUI` fields these functions read, each at Notepad++'s default with its source line.
3. **The bridge**, pure Objective-C in `NppCore.h` (no STL type, no C++ exception crosses it):
   - a messaging protocol with ADR 0008's method
     `- (NSInteger)message:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam;`
     plus one method that creates the view's lexer by name and reports failure;
   - an immutable styles object built from the bytes of one languages file and one styles file,
     returning `NSError` for unreadable XML; it answers: the language for a file name and its
     first bytes; the language's display name (what `session.xml` stores) and lexer name; the
     Default Style colours and font; the list of language names; and it applies a language, and
     the global styles, to a view that adopts the protocol;
   - a host question for "is this font installed" (STYLE-FONT-1) and the 96/72 size rule
     (STYLE-FONT-2) applied where sizes are sent.
4. **Tests** in `Tests/EditorKitTests/` (they may use a real `Editor` from EditorKit as the view:
   declare the protocol conformance for `NPEEditorView` in the test target if T2 has not added it
   yet), written first and seen failing: fixtures `LANG-01`…`LANG-05` and `STYLE-01`…`STYLE-05`
   as the two chapters define them. `STYLE-02` pins the keyword sets a C++ view receives, set by
   set, by recording the messages the extract sends.

Done when: `swift build`, `swift build -c release` and `swift test` pass (before T1: 281
EditorKit tests; the app-test count is whatever slice 2c left); both `upstream.lock` checks exit
0; `git diff --check` is clean; no file under `Sources/EditorKit` or `Sources/Tessera` changed;
the report lists every upstream range extracted, every marker, and anything that could not be
compiled without a shim it had to invent (name the shim and where it lives).

Stop and report instead of improvising when: an upstream function needs a Win32 type that has no
honest macOS meaning; the extract would need to edit a pristine file; or a fixture contradicts
the chapter (the chapter may be wrong: say which line).

## T2 — The app adopts it

1. `Editor` (or `NPEEditorView`) adopts the messaging protocol in EditorKit.
2. `LanguageCatalog.swift` is deleted. `Buffer.languageName` and the lexer come from the styles
   object: by file name and first bytes on open and on Save As (the suspected bug "Save As to a
   `.cpp` name does not apply the lexer" gets a failing test first), kept when restored from a
   session (LANG-USER-1).
3. `EditorPane.applyLanguage` asks the styles object to apply the buffer's language; a large file
   keeps the `null` lexer as today.
4. `Palette` and `EditorPaneView.applyTheme` are deleted. The view picks the light or dark styles
   object from the colour scheme and re-applies on a change (STYLE-APPEAR-1). The active tab's
   fill reads the Default Style background (STYLE-TAB-1).
5. `build.sh` copies the three XML files into `Contents/Resources`; the app loads them from its
   bundle; tests load them from the repository path. A missing or unreadable file leaves plain
   text and logs one error; the app still opens.
6. UI spec slice 2d: line-number margin width through the extracted `updateLineNumberWidth`, and
   the 6 px text inset.
7. Snapshot states for cpp, python, json, xml, bash and sql in both appearances (Markdown is a
   user-defined language in Notepad++, so `.md` stays plain text until M4).

Done when: the full suite passes; the six language snapshots show coloured text in both
appearances; on the installed build a `.py` file shows colours (window capture);
`tools/check-launch-window.sh` passes; both `upstream.lock` checks exit 0.

## T3 — `session.xml` stores the Language menu text

Notepad++ writes the Language menu's item text as a file's `lang` (`Notepad_plus::getLangFromMenu`,
`Notepad_plus.cpp:7387–7404`) and reads it back through the menu (`getLangFromMenuName`, `:7360`):
`None (Normal Text)`, `C++`, `Shell`. Tessera writes `Normal Text` for plain text, which Notepad++
does not find in its menu.

1. Extract `NppParameters::langTypeToCommandID` (`Parameters.cpp:8548`) as written.
2. A generated table of the English menu strings for the `IDM_LANG_*` commands, produced by a
   tool in `tools/` from the pinned `Notepad_plus.rc` (the way `tools/gen-codepages.swift` produces
   its tables), never edited by hand; ledger rows.
3. The bridge answers the session name of a language and the language of a session name.
4. `Session.swift` writes and reads `lang` through them.

Tests first: a session captured with a `.py`, a `.sh` and an untitled document stores `Python`,
`Shell` and `None (Normal Text)`; a session with `lang="Shell"` restores a bash buffer; an unknown
`lang` restores plain text and the unknown value is not lost on rewrite if the file is unchanged.
