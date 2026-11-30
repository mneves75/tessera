# ADR 0009 — Languages and styles through Notepad++'s own lexer setup

Status: accepted, 2026-11-10, under ADR 0002. Milestone M4a (the read half of M4, pulled ahead of
M3a by the owner on 2026-11-10).

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Context

Tessera colours only C-family files, from a hardcoded twelve-colour palette
(`Sources/Tessera/EditorPaneView.swift`), and knows five file extensions
(`Sources/EditorKit/LanguageCatalog.swift`). Every other file opens as monochrome plain text.

In Notepad++ v8.9.9 a document's look is the product of two files and about 1,800 lines of code:

- `langs.model.xml` (96 languages): extensions, comment markers, tab settings and keyword lists.
  Read by `NppParameters::feedKeyWordsParameters` (`Parameters.cpp:5982`).
- `stylers.model.xml` (93 lexer types, 53 global widget styles): colours, font flags and extra
  keywords per style. Read by `feedStylerArray` (`Parameters.cpp:5276`),
  `LexerStylerArray::addLexerStyler` (`:5437`) and `StyleArray::addStyler` (`:5463`).
- `ScintillaEditView::defineDocType` (`ScintillaEditView.cpp:1750`) picks the lexer and sends the
  styles, keyword sets, substyles and lexer properties, through `setLexer` (`:1524`), `makeStyle`
  (`:1587`), `setStyle` (`:896`), `setSpecialStyle` (`:863`), thirteen language-specific functions
  (`:971-1507`) and about seventy inline wrappers (`ScintillaEditView.h:757-1116`).
  `performGlobalStyles` (`:3173`) applies the widget styles to margins, caret, selection and
  markers.
- A file's language comes from `NppParameters::getLangFromExt` (`Parameters.cpp:4457`), exact file
  names, and `FileManager::detectLanguageFromTextBeginning` (`Buffer.cpp:1947`).

The mapping is not regular. Keyword-list indices in `langs.xml` equal Scintilla's keyword-set
numbers only on the generic path; `setCppLexer`, `setObjCLexer`, `setTclLexer` and the HTML family
each remap them, HTML embeds three other languages, and several languages set lexer properties or
word characters. The final word list for a set is the style's own words followed by the
language's (`concatToBuildKeywordList`, `:3614`).

## Decision

- **Extract, do not re-express.** The functions above are copied as written into NppCore, the way
  ADR 0007 and ADR 0008 extract the session and search code. A change may only replace a Win32,
  UI or singleton access, is marked `// upstream <file>:<line>: <what changed>`, and gets a row in
  `portability-ledger.csv`.
- **One compat `ScintillaEditView`.** ADR 0008 planned this class for search in
  `Sources/NppCore/search/`. It now lives in `Sources/NppCore/editview/` and both extracts add
  their members to it. Its `execute` sends each message to the view through the Objective-C
  messaging protocol ADR 0008 defines, so NppCore still does not link NppEngine.
- **Lexer creation is a host call.** `setLexerFromLangID` (`:2331`) calls Lexilla's `CreateLexer`,
  which NppCore cannot reach. The protocol gains one method that asks the view to create a lexer
  by name; `NPEEditorView` already does this for EditorKit.
- **Settings come from one small compat `NppParameters`.** It holds the parsed language and style
  arrays and the handful of `ScintillaViewParams`/`NppGUI` fields these functions read, each set
  to Notepad++'s default with its source line. `config.xml` replaces those defaults in M7.
- **XML enters as bytes.** The three files are vendored pristine under
  `Sources/NppCore/upstream/models/` and hashed in `upstream.lock`. Swift hands their bytes to the
  bridge, which parses them once with the vendored pugixml and returns an immutable object;
  NppCore does not read the file system, and Swift never sees XML.
- **Light and dark.** The light appearance uses `stylers.model.xml`; the dark appearance uses
  `themes/DarkModeDefault.xml`, Notepad++'s default dark theme (`Parameters.h:687`). Both are
  complete (93 lexer types), so the load-time merge (`updateFromModelXml`, `updateStylesXml`,
  `Parameters.cpp:2195-2856`), which rewrites a user's file, has nothing to do and is not
  extracted now. It arrives with user style files in M4.
- **Fonts and sizes are the macOS adaptation.** Upstream replaces a font that is not installed
  with Courier New (`ScintillaEditView.cpp:874-882`); that check becomes a host question. The host
  maps the model's default face, Courier New, and any face that is not installed to Menlo, and
  uses every other installed face as written. Point sizes are multiplied by 96/72 and rounded,
  because a Windows point is 1/72 inch at 96 dpi and a macOS point is one pixel at 1x: the
  model's 10 pt becomes 13 pt. Both rules go in `windows-mapping.md`.
- **The Swift side shrinks.** `LanguageCatalog` and the `Palette` in `EditorPaneView.swift` are
  deleted. `EditorPane` asks the bridge for a file's language and tells it to apply that language
  to a view.

## Left out, with marker comments naming the lines

User-defined languages (`setUserLexer`, `:1096-1208`), external lexers (`setExternalLexer`,
`:1210-1240`), the search-result lexer, the `.nfo` reload (`defineDocType`'s `L_ASCII` case), user
copies of `langs.xml`/`stylers.xml` in the settings folder, writing either file, the Style
Configurator and a theme picker. All belong to M4.

## Rejected: a Swift table with one descriptor per language

About seventy languages would fit a descriptor (lexer, keyword-set map, properties). It is less
code than the extract and reads well. It was rejected for the reason ADR 0008 gives: it re-derives
1,800 lines whose behaviour is in their details (the set remapping, embedded languages, the order
of `STYLE_DEFAULT`, `SCI_STYLECLEARALL` and the override layer), and every upstream change to
`ScintillaEditView.cpp` would need a manual port. M4's own exit check asks that the
lexer-per-language table match `ScintillaEditView.cpp`; compiling that file's code makes the check
true by construction.

## Rejected: record the messages once and replay them

Running the extract at build time and shipping a message script per language removes C++ from the
runtime path. It fails on calls whose results feed later calls (`SCI_ALLOCATESUBSTYLES` returns
the first substyle id that `SCI_SETIDENTIFIERS` then uses) and it would freeze the output against
user style files, which M4 must read at run time.

## Consequences

- NppCore grows by roughly 2,400 extracted lines and their ledger rows.
- ADR 0008's search extract adds its members to the shared compat class instead of creating it.
- Exit checks: every language in `langs.model.xml` resolves to a lexer the engine has; snapshots
  for cpp, python, json, xml, bash and sql in both appearances; a non-C file is coloured in the
  installed app. (Markdown is a user-defined language in Notepad++ and stays plain text until M4.)
