# 02 — `stylers.xml` and themes (M4a: read path)

Owner of the format in Notepad++ v8.9.9: `NppParameters::feedStylerArray`
(`Parameters.cpp:5276–5324`), `LexerStylerArray::addLexerStyler` (`:5437–5461`) and
`StyleArray::addStyler` (`:5463–5530`). The consumer is `ScintillaEditView::defineDocType`
(`ScintillaEditView.cpp:1750–2187`) with `setStyle` (`:896–969`), `setSpecialStyle` (`:863–894`),
`setLexer` (`:1524–1585`), `makeStyle` (`:1587`) and `performGlobalStyles` (`:3173–3381`). How the
code reaches Tessera is [ADR 0009](../../adr/0009-languages-and-styles-extract.md): these
functions are extracted, not re-expressed, so this chapter states the contract the extract must
keep and the macOS adaptations. Every rule below is unverified until its fixture exists
([14-conformance.md](../14-conformance.md)).

Scope of M4a: Tessera reads the pristine `stylers.model.xml` and `themes/DarkModeDefault.xml`
shipped in the app bundle. A user's `<settings>/stylers.xml`, other themes, the model-to-user
merge (`updateFromModelXml`, `Parameters.cpp:2195`, implemented via
`npp_core::formats::stylers::merge_stylers_from_model` and applied on startup in `themes::load`
with `<name>.bak-<YYYYMMDD>` backup through `safe_save::settings::Root`), the Style Configurator
and any write are M4.

## Schema (as v8.9.9 ships it)

```xml
<NotepadPlus modelDate="20260525">
  <LexerStyles>
    <LexerType name="actionscript" desc="ActionScript" ext="">
      <WordsStyle name="INSTRUCTION WORD" styleID="5" fgColor="0000FF" bgColor="FFFFFF"
                  fontName="" fontStyle="1" fontSize="" keywordClass="instre1" />
    </LexerType>
  </LexerStyles>
  <GlobalStyles>
    <WidgetStyle name="Default Style" styleID="32" fgColor="000000" bgColor="FFFFFF"
                 fontName="Courier New" fontStyle="0" fontSize="10" />
    <WidgetStyle name="Current line background colour" styleID="0" bgColor="E8E8FF" />
  </GlobalStyles>
</NotepadPlus>
```

The model has 93 `<LexerType>` and 53 `<WidgetStyle>` elements; `DarkModeDefault.xml` has the same
93 lexer types.

- STYLE-READ-1. A `<LexerType>` without `name` is skipped. `ext` is that lexer's user extension
  list ([langs.md](langs.md), LANG-EXT-2); it is empty for every lexer in the model.
- STYLE-READ-2. A `<WordsStyle>` or `<WidgetStyle>` without `styleID` is skipped
  (`Parameters.cpp:5455–5459`, `:5316–5320`). A `<WidgetStyle>` whose `name` was already read is
  skipped: the first one wins (`:5312–5314`).
- STYLE-READ-3. Per style (`Parameters.cpp:5463–5530`):

| Attribute | Rule |
|---|---|
| `fgColor`, `bgColor` | six hex digits `RRGGBB`, parsed base 16 and stored as a `COLORREF` (`RGB(r, g, b)`, blue in the high byte). Absent: the style's default |
| `colorStyle` | default 3 (`COLORSTYLE_ALL`). Bit 1: the foreground is applied; bit 2: the background is applied |
| `fontName` | applied only when not empty |
| `fontStyle` | bit mask: 1 bold, 2 italic, 4 underline. Absent (−1): the font style is left alone |
| `fontSize` | points; applied only when greater than 0 |
| `keywordClass` | a keyword-list name, mapped as in [langs.md](langs.md) LANG-KW-1 |
| element text | the style's own extra keywords |

## Applying a language to a view

- STYLE-LEX-1. Order (`ScintillaEditView.cpp:1750–1763`, `:2153–2186`): the *Default Style* widget
  is applied to `STYLE_DEFAULT` with both colours forced on; `SCI_STYLECLEARALL` copies it to
  every style; the indicator styles are set; the language's lexer is created and its styles
  applied; then the *Indent guideline*, *Brace highlight*, *Bad brace* and *Line number margin*
  widgets; then the language's tab settings ([langs.md](langs.md), `tabSettings`).
- STYLE-LEX-2. A lexer's styles are found by the language's name in `_langNameInfoArray`
  (`makeStyle`, `:1587–1590`). When the styles file has no `<LexerType>` of that name, nothing is
  applied and the language's text keeps the default style. Languages share styles where the table
  says so (for example `json5` uses `json`'s, `jsp` uses `html`'s).
- STYLE-LEX-3. Keyword sets. On the generic path (`setLexer`, `:1524–1585`) the word-table slot
  number is the Scintilla keyword-set number, and only the slots a language's wrapper names are
  sent. The C family, Objective-C, Tcl, TypeScript, JSON and the HTML/XML/PHP/ASP family use their
  own functions (`:971–1507`), which send slots to different set numbers and add embedded
  languages; `npp_core::lexer_setup` ports each of them as written.
- STYLE-LEX-4. The words sent for a set are the style's own keywords, a space, then the
  language's list for that slot (`concatToBuildKeywordList`, `:3614–3621`).
- STYLE-LEX-5. Substyles: `SCI_ALLOCATESUBSTYLES` on the base style, then one
  `SCI_SETIDENTIFIERS` per substyle from slots `substyle1`… (`populateSubStyleKeywords`,
  `:1508–1522`).
- STYLE-LEX-6. The generic path ends by setting the lexer properties `fold=1`, `fold.compact=0`
  and `fold.comment=1` (`:1582–1584`); language wrappers add their own.
- STYLE-LEX-7. The setup, per language (`npp_core::lexer_setup::define_doc_type`, M4 ticket 2), is
  the ordered list of what `defineDocType` sends: styles, `SCI_STYLECLEARALL`, the lexer name,
  keyword sets, properties, substyle sets, `SCI_STYLESETEOLFILLED`, `SCI_STYLESETVISIBLE` and
  `SCI_SETWORDCHARS`, from the switch at `:1837–2150`. Specifics:
  - `L_ASCII` (`:1888–1922`) creates no lexer; `L_TEXT`, `searchResult` and every type without a
    case create `null` (`:2143–2149`; the search panel sets its own, `ScintillaEditView.h:1107–1116`).
  - `getWordList` (`Parameters.h:1445–1450`) is null only for a language `langs.xml` lacks; the
    C family's doxygen set 2 is `getWordList(L_CPP, type2)`, sent only when not null, except by
    `setObjCLexer`, which sends it anyway (`:1437–1470`).
  - ASP's keywords are VB's list (`setEmbeddedAspLexer`, `:1081–1094`); `json5` uses `json`'s styles
    and lists (`setJsonLexer`, `:1045–1064`).
  - LEX-SQL-1: `sql.backslash.escapes` is `config.xml`'s `MISC` `backSlashIsEscapeCharacterForSql`
    (`setSqlLexer`, `ScintillaEditView.h:775-779`; `Parameters.cpp:7012`, on by default,
    `Parameters.h:786`), carried in `lexer_setup::Params` with the global override; a change
    restyles every open document, as `NPPM_INTERNAL_SQLBACKSLASHESCAPE` re-lexes the SQL buffers
    (`NppBigSwitch.cpp:4464-4500`). Tests `the_sql_lexer_takes_the_backslash_option`,
    `highlight::tests::the_sql_backslash_option_restyles_open_documents`. The
    `SCI_STYLESETVISIBLE` value uses Notepad++'s default (`_ccUniEolShow`, true).
  - Indicators, the fold margin, the isCJK code page, tab settings and indentation guides are not
    part of it.

  Checked against goldens recorded from the archived extract for the 96 languages with the light
  model, the dark theme and the model with every keyword class given its own keywords (ADR 0017,
  `lexer_setup_matches_extract_goldens`). `L_USER` is not among them.
- STYLE-LEX-8. `L_USER` (`:1880–1886`, `setUserLexer` `:1096–1208`) creates `user`, then, when the
  buffer has a UDL:
  - properties `fold=1`, `userDefine.isCaseIgnored`, `.allowFoldOfComments`, `.foldCompact` and
    `.prefixKeywords1`…`8`;
  - each of the 28 lists in order: the 13 with a `setLexerMapper` name
    (`UserDefineDialog.h:227–239`) raw to that property, the other 15 to keyword sets 0…14 after
    unquoting (`:1129–1177`). In quotes, a space between two non-space bytes becomes `\v` (double)
    or `\b` (single) and other spaces drop; `\` escapes `"`, `'` and itself. Bytes compare as
    MSVC's signed `char`, so a UTF-8 byte inside quotes counts as a space;
  - `userDefine.forcePureLC` and `.decimalSeparator`;
  - for each style, `userDefine.nesting.NN`, then the style, its colours as `COLORREF`.

  Tessera leaves out `userDefine.udlName` and `.currentBufferID` (`:1185–1189`), pointer values in
  Notepad++: the lexilla crate sets one key per document. Tests derived by hand
  (`lexer_setup::tests`).
- STYLE-OVR-1. `setStyle` (`:896–969`) applies the *Global override* widget over every style
  according to `GlobalOverride`'s seven flags (`Parameters.h:355–361`), read from `config.xml`'s
  `globalOverride` (`Parameters.cpp:6771–6781`), all off by default. Each enabled colour
  replaces the style's; a colour the widget leaves transparent drops the style's own, except on
  `STYLE_DEFAULT`, which keeps its colour (`:908–931`). Font and size apply when the widget has a
  face or a size above 0; bold, italic and underline only when the widget has a font style
  (`:934–962`). Every style the setup sends goes through `setStyle` except the line numbers and
  `L_ASCII`'s default, which go through `setSpecialStyle` (`:1922`, `:2169–2173`)
  (`lexer_setup::GlobalOverride`). A change to the flags restyles every view
  (`highlight::set_global_override`). Tests: `lexer_setup::tests::the_global_override_*`,
  `the_setup_overrides_all_but_the_line_numbers`, `highlight::tests::the_global_override_restyles_open_documents`.

### The view's styles (`npp_core::view_style`, M4 ticket 3)

What the 256 styles a Lexilla style byte selects hold after `defineDocType`'s style steps:
`ViewStyles::from_calls` replays the setup's `Style` and `ClearAll` calls (STYLE-LEX-7) in order.

- STYLE-VIEW-1. Start from Scintilla's style, black on white with no face or size of its own
  (`scintilla/src/Style.h:48–49`). Apply the first widget with `styleID` 32 to `STYLE_DEFAULT`
  with `colorStyle` forced to 3 (`ScintillaEditView.cpp:1752–1757`), then `SCI_STYLECLEARALL`
  (`:1759`; `ViewStyle::ClearStyles`, `ViewStyle.cxx:467–479`). That copies style 32 to every
  other style, sets style 33's background to `Platform::Chrome()` (`E0E0E0`,
  `cocoa/PlatCocoa.mm:2288–2290`) and gives style 38 grey `808080` on white. A styles file with
  no styles leaves exactly this.
- STYLE-VIEW-2. `setSpecialStyle` (`:863–894`) sets only what a style names:
  - the foreground if `colorStyle` has bit 1, and the background if it has bit 2;
  - the face when it is not empty;
  - bold, italic and underline from `fontStyle` unless it is −1;
  - the size when it is above 0.

  A colour that is applied is sent as its `COLORREF`, and Scintilla keeps the low 24 bits
  (`ColourRGBA::FromIpRGB`, `Geometry.h:222–225`). So an absent or non-hex colour (`0xFFFFFFFF`)
  that is applied paints white.
- STYLE-VIEW-3. `makeStyle` (`:1587–1602`) applies every style of the language's `<LexerType>`
  (`getLexerStylerByName`), once per language the setup names and in that order. A later
  language overwrites an earlier one's style of the same ID. No `<LexerType>` applies nothing.
  Two setters also call `setStyle` with styles they build:
  - `setJsLexer` without a `javascript.js` lexer applies the `javascript` styles under C++ IDs
    (`:1335–1351`, `SCE_HJ_DEFAULT` 41 to `SCE_C_DEFAULT` 0 and ten more) before its own
    `makeStyle` (`:1356`);
  - `setUserLexer` applies a UDL's styles (`:1196–1207`).

  Each such style applies under its own ID, as STYLE-VIEW-2 says.
- STYLE-VIEW-4. Then the widgets found by ID (`StyleArray::findByID`, `Parameters.h:392–397`, the
  first of that ID): 37, 34 and 35 through `setStyle`, then 33 through `setSpecialStyle`
  (`:2153–2172`). They override the lexer's styles of those IDs; no other ID is touched.
- STYLE-VIEW-5. `L_ASCII` (`:1888–1922`) applies an extra style to `STYLE_DEFAULT` and clears
  again before the widgets:
  - The face is *Lucida Console* at 10, with the colours and `colorStyle` of the `nfo` lexer's
    `DEFAULT`.
  - When that `DEFAULT` names a face, its face and, unless −1, its size and font style replace
    them.
  - With no `nfo` lexer the colours are unset and still applied: white on white.
- STYLE-VIEW-6 (Tessera deviations). A `styleID` outside 0–255 changes nothing; Scintilla would
  grow its table (`ViewStyle.cxx:457–461`) for a style no lexer byte selects. Each view starts
  from STYLE-VIEW-1's state, where Scintilla keeps whatever the previous language left in the
  `STYLE_DEFAULT` fields the new Default Style does not name. With the shipped files Default
  Style names every field, so the two agree.
- STYLE-VIEW-7. The overlay carries a style's foreground, bold, italic and underline, and its
  background only where it differs from style 32's. A distinct lexer face or point size reaches
  the painted text and caret coordinates even when colors and traits equal Default Style's
  (`ScintillaEditView.cpp:863–894`, STYLE-FONT-1/2).
  With mixed sizes or mixed faces across buffer styles (excluding non-buffer widget styles 33–39
  such as Line Number Margin and Call Tip), uniform rows share a baseline from the configured
  styles' maximum ascent and descent (`ViewStyle.cxx:381–423,799–809`). Painting and wrapping
  publish the same document-wide lexer ranges. The wrapper measures actual advances for logical
  native glyph order and uses sized character widths for reordered glyphs. Zed still expands tabs
  into spaces. See [Mixed lexer font sizes](../../specs/mixed-style-metrics/spec.md).
- STYLE-VIEW-8. A lexed range's style bytes become runs: maximal byte ranges of one style.

### Painting (`crates/tessera/src/highlight.rs`, M4 ticket 3)

- STYLE-PAINT-1. Each buffer has one Lexilla document holding its text, set up by the
  `defineDocType` calls of its document's language (STYLE-LEX-7; the language is the per-buffer
  registry's, ADR 0017). A setup is applied in order: `setLexerFromLangID` creates the document
  (`ScintillaEditView.cpp:2331-2339`), then keyword sets, properties and substyles go to it; the
  style calls make the view (STYLE-VIEW-1..5). A setup with no lexer (`L_ASCII`, `:1888-1922`)
  lexes with `null`, which leaves every byte at style 0 as a view with no lexer does. A
  language change, or a change of appearance (STYLE-APPEAR-1), sets the document up again from
  the buffer's text; an edit is applied to it as the buffer took it (Scintilla's
  `Document::ModifiedAt`, `Document.cxx:1446-1449`, moves the styled mark back to the edit).
  Split panes share the buffer's document.
- STYLE-PAINT-2. A run is painted where an overlay, font face or size differs from Default Style's
  (style 32). An underlined Default Style also paints runs that inherit its underline. Foreground
  and background matching Default Style's use the editor theme. Each style byte is one overlay key;
  adjacent runs whose overlay, face and size are the same are one run, under the first one's key.
- STYLE-PAINT-3. An editor paints its visible rows and one screen above and below (display rows:
  a window's edge may fall inside a soft-wrapped line, and the range starts and ends there), styled first
  up to the window's end, as Scintilla styles what it shows (`Editor::StyleToPositionInView`,
  `scintilla/src/Editor.cxx:5376-5392`, `PositionAfterArea` `:5364-5373`, `EnsureStyledTo`). It
  repaints after each edit of the buffer from any pane, each scroll, and each change of the
  rows shown that emits no event (a fold, a resize, a new wrap width: the editor only notifies,
  `editor/src/fold.rs:589-601`, `scroll.rs:401-410`); a notify that changes neither the range,
  the text, the language nor the appearance paints nothing. Before its first layout, when its
  height is not known, it paints 100 rows.
  Styling is bounded as Notepad++'s is: it sets `SC_IDLESTYLING_ALL`
  (`ScintillaEditView.cpp:396`), so Scintilla styles at most about 20 ms past the styled end per
  paint (`StyleAreaBounded`, `scintilla/src/Editor.cxx:5428-5440`, `:5400`) and the rest in idle
  time (`IdleStyle`, `:5442-5450`). Tessera styles at most 1 MiB (`STYLE_BUDGET`) per paint, then
  paints again on a later turn of the main thread, after queued input, until the window is
  styled. Past the styled end a cell keeps its last style, shifted by the edits since, as
  Scintilla's cells do, so a far pane keeps its colours until the styling reaches it; a region
  never styled paints as Default Style. The bound is in lines, as Scintilla's: it styles to a line
  start and always at least one line on (`PositionAfterMaxStyling`, `Editor.cxx:5393-5410`;
  `LineFromPositionAfter`, `Document.cxx:601-612`), so one line longer than the budget is styled
  whole in one turn, in Tessera as in Notepad++. Styling part of a line would lex it again from
  its start on every step (`EnsureStyledTo`, `Document.cxx:2652-2666`). A 52 MB single-line file
  therefore takes the whole lex on its first paint, about a second optimised at the measured
  rate. Idle styling stops at the window's end for uniform sizes. With mixed sizes it continues
  through the document and publishes the complete style snapshot with the wrap map. Each such
  refresh compares the document's style bytes with the ones its last snapshot was built from,
  each where the edits since moved it, and builds runs again only over the stretches that
  differ, so two distant edits rebuild two stretches (audit 0.6.0 ticket 05). Lexilla reports no
  restyled range, so the read and the comparison stay whole-document: measured optimised on
  50 MiB of C++, the read takes 37-40 ms and the comparison 1.1-1.5 ms per refresh. Zed's display
  takes the styled ranges only as one whole set (`DisplayMap::set_lexer_wrap_styles`,
  `vendor/zed/editor/src/display_map.rs:1258`, no ranged update), so each refresh anchors every
  run again and hands the set over: a residual. Measured in the unoptimised test build on 1.3 MB
  of C++ (500,000 runs), one edit spent 6.0-6.5 s anchoring and 1.3-2.3 s in the hand-over (four
  edits); no optimised figure was taken.
  Cost, measured optimised (`million_lines_first_paint_at_the_end`, 1,000,000 lines, 52 MB of
  C++): one bounded step and its paint, 18.7 and 20.1 ms in two runs; an edit at the top and its
  first screen, 2.3-2.9 ms. Unbounded, a far window took 0.9-1.2 s; bounded, it fills in about
  50 such steps.
- STYLE-PAINT-5. Zed's grammars add no colour: every theme Zed registers gets an empty syntax
  table at start-up (ADR 0017), so a built-in grammar keeps brackets, indentation and outline
  only. Which styles a view paints follows the system appearance (STYLE-APPEAR-1), read when Zed
  reloads its theme on an appearance change (`workspace/src/workspace.rs:2060-2066`); every
  editor is repainted then.
- STYLE-PAINT-4. Normal Text, NFO and Search result colour nothing in an editor: each is lexed by
  `null`. Search result has no case in `defineDocType` and falls to `L_TEXT`'s (`:2144-2150`);
  its own lexer colours the Find results panel only (M3).

## Global styles

`performGlobalStyles` (`ScintillaEditView.cpp:3173–3381`) maps widget styles by name:

| Widget | Drives |
|---|---|
| Current line background colour | `SC_ELEMENT_CARET_LINE_BACK`, when current-line highlighting is on |
| Selected text colour | `SC_ELEMENT_SELECTION_BACK` and `SC_ELEMENT_SELECTION_INACTIVE_BACK` (background); the text elements only when "selected text foreground single colour" is on |
| Multi-selected text color | `SC_ELEMENT_SELECTION_ADDITIONAL_BACK` |
| Caret colour · Multi-edit carets color | `SC_ELEMENT_CARET` · `SC_ELEMENT_CARET_ADDITIONAL` |
| Edge colour | `SCI_SETEDGECOLOUR` |
| Fold margin | `SCI_SETFOLDMARGINCOLOUR` and `SCI_SETFOLDMARGINHICOLOUR` |
| Bookmark margin · Change History margin | `SCI_SETMARGINBACKN`; each falls back to *Line number margin*'s background |
| Change History modified / revert modified / revert origin / saved | marker and indicator colours |
| URL hovered | `SCI_INDICSETHOVERFORE` |
| Fold · Fold active | fold marker colours (`getFoldColor`, `:4645`) |
| White space symbol · EOL custom color · Non-printing characters custom color | whitespace and representation colours |

- STYLE-GLOBAL-1. A widget missing from the file leaves the colour `performGlobalStyles`
  initialises it with (`colors.h:35–39`); `npp_core::theme` keeps those initial values.
- STYLE-GLOBAL-2. The view settings these functions read (`ScintillaViewParams`, `NppGUI`) take
  Notepad++'s defaults until `config.xml` is read (M7). Each default is set in the compat
  `NppParameters` with its upstream source line.
- STYLE-GLOBAL-3. The widgets that colour Notepad++'s own Win32 controls (the *Active tab*,
  *Inactive tabs*, *Tab color* and *Find status* families) are read and kept, and drive nothing:
  Tessera's chrome follows the system appearance
  ([12-macos-integration.md](../12-macos-integration.md)).
- STYLE-GLOBAL-4. `npp_core::theme::global_colours` (M4 ticket 5) gives the colours ADR 0017
  renders, each from the first widget of its name:
  - the current line from *Current line background colour*'s background, only while the current
    line is highlighted (`LINEHILITE_HILITE` by default, `Parameters.h:917`);
  - the selection from *Selected text colour*'s background (grey `808080` without it); its
    foreground only with "selected text foreground single colour", off by default (`:943`);
  - the caret, the edge and white space from the foreground of *Caret colour* (black), *Edge
    colour* (`C0C0C0`) and *White space symbol* (black).

  An omitted attribute is `STYLE_NOT_USED` and paints white: Scintilla keeps a colour's low 24
  bits (`setElementColour`, `ScintillaEditView.h:696`; `ColourRGBA::FromIpRGB`). The other rows of
  the table are kept for round-trip and not rendered (ADR 0017).

## Themes (`npp_core::theme`, M4 ticket 5)

- STYLE-THEME-1. A theme's name is its file name without the extension `PathFindExtension` finds
  (`getThemeFromXmlFileName`, `Parameters.cpp:902–909`; LANG-EXT-1): `my.theme.xml` is `my.theme`.
- STYLE-THEME-2. The list (`Parameters.cpp:1563–1565`, `Notepad_plus_Window.cpp:229–275`), in this
  order:
  1. `Default (stylers.xml)`, the user `stylers.xml`;
  2. every file of the user `themes` folder, with no check for a repeated name;
  3. each installed theme whose name is not yet listed (`lstrcmp`, case matters), saved to a copy
     of the same file name in the user folder.

  When the user folder is the install folder, only the installed themes are listed, with no save
  path. Upstream reads each folder in directory order; Tessera takes the caller's order.
- STYLE-THEME-3. An imported file joins the list only when its name is new
  (`IDM_SETTING_IMPORTSTYLETHEMES`, `NppCommands.cpp:3449–3472`). Upstream copies it into the
  install `themes` folder, overwriting, and never parses it (`addNppComponents`,
  `Notepad_plus.cpp:7261–7300`). Tessera copies it into the user `themes` folder, since the
  app bundle is read-only, replacing a file of the same name, and first refuses a file
  `StylersFile::parse` rejects (blank, malformed, or over 64 MB), naming each refused file in a warning (`themes::import`, `themes::import_command`).
  A file that is already the one it would replace (picked from the user `themes` folder, by any
  spelling) is left untouched, not rewritten: it keeps its inode. The door judges this on the
  entry, not followed (`Root::holds`).
  Every styles file Tessera reads in its settings folder (`stylers.xml`, a theme) goes through
  the settings door (`03-editing.md`, "The settings door"). It must be a regular file with one
  name, opened without waiting (`O_NONBLOCK`) and never through a link, checked on that handle,
  and read from it to at most the limit. A link to `/dev/zero` or a FIFO is refused at once,
  never read to its end or waited on (`styles_reads_are_bounded`; the door's checker covers
  swaps). The file the user picks to import is resolved once with `realpath` (links on its path
  followed, since `/tmp`, `/var` and many user folders are links), and that file is read with
  nothing followed: through the door when it is in the settings folder, opened
  `O_NOFOLLOW_ANY | O_NONBLOCK` and checked by `fstat` otherwise, so a link swapped in after the
  pick is refused (`Root::read_source`, `an_import_reads_its_source_without_links`).
  The copy goes in through the door's write, so a target that is a link (even one leading to
  the very file imported), or a linked `themes` folder, is refused (`Refusal::Settings`), and an
  import never writes a file elsewhere. A link swapped in before the bytes land is replaced as
  an entry, never followed (`import_never_writes_through_a_link_in_themes`).
  Only an `.xml` file is imported (`Refusal::NotXml`), the rule start-up lists themes by and
  the filter of upstream's import panel (`NppCommands.cpp:3452`), so an imported theme is still
  listed after a restart; Zed's panel has no filter.
  The list holds no installed themes: the bundle ships no `themes` folder yet.
- STYLE-USER-1. Tessera's styles come from its settings folder (`01-architecture.md`):
  `stylers.xml` for light, seeded when missing (`Parameters.cpp:1525-1530`), and
  `themes/DarkModeDefault.xml` for dark. The factory styles derive from Notepad++'s models
  with Default Style set to the One editor foreground and background and to Lilex at 11 Windows
  points (STYLE-FONT-1/2). Existing and imported XML files retain their declared colors and
  typography. A file that cannot be read or does not parse
  leaves the factory styles and is logged: upstream shows a message box and keeps none of the file
  (`Parameters.cpp:1539-1557`), and Tessera has no window yet. A file the settings door
  refuses (a link, no regular file, too large) is shown instead: the first window names it in
  a notice, once (`refused_settings_files_are_noticed_once`). `themes/` is made at start-up.
  Tessera deviation (data safety): the copy is made only where no entry is, by the door's seed,
  so a `stylers.xml` that is a link leading nowhere is left alone and its target is never
  created. The shipped styles are then used (`seeding_never_follows_a_dangling_link`). Upstream checks `doesFileExist`, then
  `CopyFile` with `bFailIfExists` (`Parameters.cpp:1526-1530`).
- STYLE-ZED-1. A customized appearance's styles become a Zed theme, *Tessera Light* or *Tessera Dark*,
  selected by STYLE-APPEAR-1 (ADR 0017): Zed's own theme of that appearance with an
  empty syntax table, whose editor colours are Default Style's foreground and background, the
  line number margin's (style 33) foreground and background, the indent guide's (style 37)
  foreground, and STYLE-GLOBAL-4's current line, selection, caret, edge and white space.
  Styles 33 and 37 are set after `SCI_STYLECLEARALL`, so a missing one is Default Style
  (`ScintillaEditView.cpp:1750-1760`, `:2154-2174`). Custom buffer typography comes from Default
  Style (STYLE-FONT-1/2), with Scintilla's 10 points when the file gives none. New styles repaint
  every editor (`highlight::set_styles`): the mirrors and paint records are dropped, which lets
  the repaint past the guard that skips unchanged paints (STYLE-PAINT-3).

## The Style Configurator's model (`npp_core::style_config`, M4 ticket 6)

- STYLE-CONF-1. For a style, the controls show (`setVisualFromStyleList`,
  `WordStyleDlg.cpp:1198–1354`):
  - each colour well, enabled with the colour when its high byte is not `0xFF`, checked by its
    `colorStyle` bit. *Selected text colour*'s foreground stays disabled while "selected text
    foreground single colour" (`selectedTextForegroundSingleColor`) is off (`:1243–1251`) and
    enabled while it is on, its label greyed alike (`:211-215`). Tessera shows an unset well off; upstream
    keeps the previous style's colour and check in it;
  - the font name, size and style boxes, enabled when the style has a `fontName` attribute
    (`_isFontEnabled`); bold, italic and underline from `fontStyle`, all clear when it is −1;
  - for a style with a keyword class, the language's list for that class (`getWordList`, `""`
    when `langs.xml` lacks the language) and the style's own keywords;
  - the *Global override* controls for that style only (`:1202–1206`).
- STYLE-CONF-2. The size list is `fontSizeStrs` (`NppConstants.h:300`), unsorted, blank first.
  The item shown is the blank one for −1 or a size of 100 or more; otherwise the first item that
  starts with the size's digits (`CB_FINDSTRING`, `:1278–1289`). So 1 shows `10`, 2 shows `20`, and
  13 or 0 select nothing.
- STYLE-CONF-3. Edits (`:806–912`):
  - a colour sets the colour and its `colorStyle` bit from the well's check;
  - picking the blank size makes it 0 (applied as nothing, STYLE-VIEW-2), any other the number;
  - a font-style box first turns an unset `fontStyle` into 0, then sets or clears its bit, or
    leaves it when indeterminate;
  - the user extensions keep at most 255 UTF-16 units (`WM_GETTEXT` into 256). Tessera drops a
    character cut in two rather than keep half a surrogate pair;
  - the user keywords are the box's text.

  Font names come from the host's font list. Saving is STYLE-WRITE's.

## The Style Configurator (`tessera::configurator`, M4 ticket 6)

- STYLE-CONF-4. Settings > Style Configurator... (`IDM_LANGSTYLE_CONFIG_DLG`,
  `NppCommands.cpp:3898–3912`) opens a dialog over the current appearance's styles. The language
  list is *Global Styles*, then every lexer by `desc` in the sorted order
  (`loadLangListFromNppParam`, `WordStyleDlg.cpp:626–647`); the style list is the selected
  entry's styles in file order, the first selected (`setStyleListFromLexer`, `:1003–1052`). The
  user extensions box shows for a lexer only (`:1037–1041`). There is one dialog, as Notepad++
  has one `WordStyleDlg` (`Notepad_plus.h:363`) that the command shows again
  (`WordStyleDlg.cpp:1372–1384`): with it open, the command in its window or another brings it
  forward and opens no second one, so one dialog owns the preview.
  Tessera titles the dialog and labels its language and style lists as in `WordStyleDlg.rc:28–38`.
  The dialog fits its editor window in either appearance. The two lists and style properties
  scroll within the dialog, leaving Save & Close and Cancel visible.
- STYLE-CONF-5. Each edit applies at once (`apply(GENERAL_CHANGE)`, `:285–327`, `:495–508`):
  every view repaints with the edited styles (`highlight::set_styles`), the user extensions
  included (upstream applies those with `NO_VISUAL_CHANGE`; the next file opened is detected with
  them either way). Refilling the boxes from a style is no edit (`:1022–1036`). Save & Close
  becomes available after an edit or a theme change (`:1036`, `:914–956`).
- STYLE-CONF-6. Save & Close (`:382–415`) writes the styles through `writeStyles`'s patch of the
  file they were read from (STYLE-WRITE), atomically through `safe_save`: the light default to
  `stylers.xml`, and named themes under the user's `themes/` directory. The shipped
  `DarkModeDefault.xml` is written there when needed, as an installed theme saves to the user's themes folder
  (`Notepad_plus_Window.cpp:261–273`, `Parameters.cpp:8932–8937`). Tessera deviation (data
  safety): a user file that failed to load is not saved over, and the failure is shown; nor is
  a file whose save would go through a link (a link at the file or a linked `themes` folder,
  `Refusal::Settings`), whether it is there at the start or swapped in before the bytes land.
  The save goes through the settings door's write, as the import does. Cancel,
  Escape, a click outside the dialog and closing its window (which Zed does without dismissing
  the modal, `multi_workspace.rs:555`) restore the styles at open, or at the last save, and
  repaint (`IDCANCEL`, `:338–380`).
- STYLE-CONF-7. The theme selector lists the available XML themes for the current appearance
  (`WordStyleDlg.cpp:95–113,914–956`). It previews the chosen theme and asks whether to save
  or discard any pending edits before switching. Save & Close persists the chosen theme for
  that appearance, and Cancel restores the last saved palette (`:338–415`).
  The font control opens the macOS Fonts panel (`:495–508`); size and style buttons stay in
  the dialog. The app bundle registers its Lilex faces for the app so the editor's default
  font is available in the native panel. Colour swatches open the macOS Colors panel
  (`:187–229,549–606`), and the adjacent
  `RRGGBB` fields accept six hexadecimal digits. A color entered in an unset well enables it.
  Text, carets and selections in the dialog's transparent color fields use the interface
  palette. The swatches and document preview show the style's colors.
  The selected-text foreground is editable when its preference enables it (`:211–215,1250–1261`).
  Default extensions and keywords are read-only, and user keywords can span multiple lines
  (`WordStyleDlg.rc:39–64`, `WordStyleDlg.cpp:1323–1349`). Both keyword boxes keep their height
  inside the scrolling properties pane of a compact window. Transparency applies to the dialog and
  is adjusted in steps (`WordStyleDlg.cpp:265–268,417–428,1360–1368`).
  Go to settings opens the chosen style's Preferences page and focuses its target checkbox
  where Tessera has one. Returning keeps the style preview
  (`WordStyleDlg.cpp:329–335,1056–1181`, `NppBigSwitch.cpp:3702–3708`).
  The *Global override* style shows its seven checks
  (`WordStyleDlg.rc:67–73`, `showGlobalOverrideCtrls`, `:1196–1210`): each sets that
  `globalOverride` flag in `config.xml` and restyles at once (`:432–489`), and Cancel puts the
  flags at open back (`restoreGlobalOverrideValues`, `:1419–1423`;
  `configurator::tests::the_global_override_checks_set_the_flags`).

## Writing (M4)

Notepad++ never serializes its model. It loads a styles file with pugixml 1.16
(`NppXml.h:39–41`: escapes, end-of-line normalization, comments and the declaration kept,
whitespace-only text dropped), and `writeStyles` (`Parameters.cpp:8847–8941`) patches that tree:
each `<LexerType>` gets `ext`, each `<WordsStyle>` and `<WidgetStyle>` found by name goes through
`writeStyle2Element` (`:8983–9044`), and the tree is saved with a four-space indent,
`format_indent | format_save_file_text` (`NppXml.h:47–48`). `npp_core::formats` ports both.

- STYLE-WRITE-1. `writeStyle2Element`: a colour whose high byte is not `0xFF` is written as six
  upper-case digits; `colorStyle` is removed when 3 and written otherwise; `fontName` replaces
  only a different existing value; `fontSize` is written unless −1 (0 as `""`); `fontStyle`
  unless −1; the keywords replace the last child's value or become a text child.
- STYLE-WRITE-2. pugixml's layout (`pugixml.cpp:4018–4451`, `:7906–7932`): the existing
  declaration with no space before `?>`, or `<?xml version="1.0"?>` when the file has none,
  names and `xmlns` declarations as written, one space between attributes, ` />` for an empty
  element, `&`, `<` and `"` escaped in attributes (`>` and `'` not), `&`, `<`, `>` in text, a
  control character as two decimal digits (`&#09;`, Notepad++'s change to pugixml), `--` in a
  comment written `- -`. `format_save_file_text` on Windows makes every line end CR LF; Tessera
  writes those Windows bytes.
- Round trip. An unchanged shipped file is not reproduced byte for byte, by Notepad++ either:
  `stylers.model.xml` differs only by the rules above (pinned by `stylers_model_round_trips`).
  What holds for the model and the 22 themes is parse → write → parse gives an equal model, and
  the written bytes are a fixed point of the writer (plan decision, 2026-11-16).
- STYLE-WRITE-3 (Tessera deviation, data safety). Upstream finds a lexer and a style by name, so
  two styles of one name in a lexer (Bespin's `raku` has two `DEFAULT`, styles 0 and 24) both
  receive the first one's values and the second is lost on save. Tessera's model keeps lexers
  in file order (lookups and LANG-EXT-2 use the sorted order) and matches the n-th lexer or
  style of a name with the n-th element of that name; with unique names the two agree. Widget
  styles keep upstream's lookup (the reader keeps only the first of a name).
- STYLE-READ-4 (Tessera deviations, bounds). A file over 64 MiB, nesting deeper than 64 elements
  (roxmltree's parser recurses), with more than 256 attributes on one element or a million in
  all (roxmltree compares each attribute with the element's earlier ones; the shipped files have
  at most 8 and 13,327), with more than 1,024 namespace declarations in all (roxmltree inserts
  each into a sorted vector, `lib.rs:721-733`; the shipped files declare none), with more than a
  million nodes (`FormatError::TooManyNodes`; each CDATA section counts, though roxmltree merges
  them, `parse.rs:599-640`), not UTF-8, with a DTD or an
  undeclared entity, or with more than one root element is a typed error where pugixml would
  read it. A CDATA section is a child of its own, as in pugixml, so only text before it supplies keywords. These apply to `langs.xml` too.
- STYLE-READ-5 (Tessera deviation, data safety). A character reference to a surrogate or past
  U+10FFFF (`&#xD800;`, `&#1114112;`) is refused as `FormatError::InvalidCharacterReference` with
  the byte offset of its `&`. pugixml encodes the raw value (`pugixml.cpp:2595-2602`,
  `:1561-1602`), which no Rust string holds. The structural parser in roxmltree 0.21.3
  would reject these references before Tessera could report their byte offsets. Tessera masks
  them in the structural copy and validates the original text and attribute values. A reference
  to any other value is decoded as pugixml decodes it (`pugixml.cpp:2546-2602`), including the
  control characters Notepad++'s writer emits as `&#01;` (`:4061-4068`), which XML 1.0 and
  roxmltree refuse; U+FFFE and U+FFFF, which pugixml writes raw (`:1974`), are read too. roxmltree
  parses a copy with those masked to the same length, and every value is read from the file
  itself. A decoded U+0000 ends the value, as pugixml's C strings do. Applies to `langs.xml` too.
- STYLE-READ-6 (Tessera deviation, parser choice). A name with a prefix no `xmlns:` declaration
  binds (`<NotepadPlus p:a="1"/>`) is refused as `FormatError::UndeclaredPrefix("p")`: roxmltree
  resolves every prefix (`parse.rs:1274-1284`), where pugixml stores names literally
  (`pugixml.cpp:3373-3401`). Declared prefixes and `xmlns` attributes are kept as written. No
  shipped file uses a prefix. Applies to `langs.xml` too.

- STYLE-WRITE-VALID. What Tessera writes validates against Notepad++'s own schema, `Test/xmlValidator/theme.xsd` (the check `validator_xml.py` runs in Notepad++'s CI): `stylers.model.xml` and every shipped theme, each read and written by Tessera, pass `tessera_s_written_stylers_and_langs_validate` (XML-VALID-1, `crates/npp_core/tests/xml_validity.rs`). No XSD crate is in Cargo.lock, so the test reads the subset of XSD the schema uses from the file itself and refuses any other construct; Notepad++'s own files validating is its control. Run with `TESSERA_NPP_ORACLE=<npp clone>`.

- MODEL-RT-1. `stylers.model.xml`, and each of the 22 shipped themes, read and written by Tessera from the Notepad++ clone, is semantically identical to the input (same elements, attributes, text and comments, layout aside) except for `writeStyle2Element`'s rewrites (colours upper-cased, `colorStyle` 3 removed, `fontSize` 0 written empty, `fontStyle` written as the number pugixml's `as_int` reads, so `""` becomes `0`), and a fixed point of the writer: `shipped_model_files_round_trip` (`crates/npp_core/tests/model_round_trips.rs`, run with `TESSERA_NPP_ORACLE=<npp clone>`). Bytes differ because Notepad++'s own save reformats.

## macOS adaptation

- STYLE-APPEAR-2. An uncustomized editor uses the bundled Zed One Light and One Dark palettes.
  A new Tessera profile follows the system appearance. A named Notepad++ theme or a change to the
  active XML global colours uses the Notepad++ palette for that appearance. `DarkMode colorTone`
  with a non-default tone also uses the Notepad++ dark palette. Font-only changes retain the
  current palette. The Style Configurator previews the current edits and Cancel restores the
  appearance that was active when it opened (STYLE-CONF-5). Language token colours still come
  from Lexilla and the XML styles, with the large-file rules in STYLE-PAINT-3.
  [Zed factory settings at v1.28.1](https://github.com/zed-industries/zed/blob/v1.28.1/assets/settings/default.json).
- STYLE-APPEAR-1. `config.xml`'s `DarkMode` chooses the appearance (`Parameters.cpp:
  7040-7100`, `npp_core::theme::Choice`): `enableWindowsMode` follows the system's light or dark
  mode (`NppDarkMode.cpp:482-497`); otherwise `enable` paints the dark styles and `no`, the
  default, the light ones, whatever the system's mode. Zed's own mode follows the same choice.
  The light styles are `stylers.xml`, or `themes/<lightThemeName>` when it names a file other
  than `stylers.xml` (`NppDarkMode::getThemeName`, `NppDarkMode.cpp:576-580`), `stylers.xml`
  again when that file is missing; the dark styles are `themes/<darkThemeName>`
  (`DarkModeDefault.xml` when empty, `Parameters.cpp:7082-7084`, `Parameters.h:687`), the
  shipped theme when the user has no such file (STYLE-USER-1). A name that is a path or `..` is
  the default. The Style Configurator saves each appearance to the file it was read from
  (`Notepad_plus.cpp:8795-8835`). Tessera reads `DarkMode` when the preferences apply, so a
  change re-reads the files, re-applies the language to every view and sets the buffer font
  from that appearance's styles, as does a change of the system's mode while followed. The
  theme picker is in the Style Configurator (STYLE-CONF-7). Tests:
  `themes::tests::the_dark_mode_fields_choose_the_styles`,
  `npp_core::theme::tests::the_dark_mode_fields_choose_the_appearance_and_files`.
- STYLE-FONT-1. Upstream replaces a face that is not installed with `DEFAULT_FONT_NAME`
  (`ScintillaEditView.cpp:872–883`). Tessera strips matching outer `'...'` or `"..."` quotes and
  whitespace when resolving `fontName` (without rewriting XML until the user saves), then matches
  case-insensitively across installed families (including bundled Lilex) and CoreText face
  descriptors (PostScript name, display name, or `family + " " + style`), mapping CoreText weight
  and slant traits to CSS weights (`100`–`900`) and italic; Menlo is used only when no installed
  family or face matches. A Default Style face weight (such as `SemiBold`, 600) is preserved across
  non-bold syntax tokens unless the token overrides `fontName` or clears Default Style's explicit
  `bold` bit. The factory Default Style explicitly names Zed's Lilex. Choosing Courier New or
  another family/weight in Style Configurator stores the family name for Regular/Bold (`fontStyle`
  carries bold) or the clean upright face display name (e.g. `"Geist Mono SemiBold"`) with
  `bold=false` for intermediate weights so XML round-trips without non-standard attributes. Style
  Configurator previews the result immediately, including the Default Style's weight, bold, and
  italic, and preserves View zoom changes made while the dialog is open.
  Zed uses GPUI to browse font families. Tessera's AppKit Fonts panel gives access to the
  family's faces and point sizes. [Zed font-family picker at v1.28.1](https://github.com/zed-industries/zed/blob/v1.28.1/crates/settings_ui/src/components/font_picker.rs#L9-L33).
- STYLE-FONT-2. Point sizes are multiplied by 96/72 and rounded to the nearest integer: a Windows
  point is 1/72 inch at 96 pixels per inch, a macOS point is one pixel at 1x. The factory's
  11 pt appears at 15 px, and 10 pt appears at 13 px. A size change preserves the current View
  zoom offset.
- [Mixed lexer font sizes](../../specs/mixed-style-metrics/spec.md) define the shared baseline,
  styled caret geometry, and physical-line tab stops.
- STYLE-TAB-1. The active tab's fill in the tab bar is the *Default Style* background of the
  current appearance, so the tab joins the editor ([ui-chrome spec](../../specs/ui-chrome/spec.md), slice 2a).

## Edge cases

- Blank or malformed file: no styles; every view shows Scintilla's built-in default style, with
  one logged error, and the app still opens.
- A colour that is not six hex digits: whatever `hexStrVal` yields, as upstream: `strtol` base 16
  with a 32-bit `long`, −1 unless the whole text is consumed, `""` is 0. So `""` is black, `"FFF"`
  is red 00, green 0F, blue FF, and `"GGGGGG"` is not set (`colour_text_follows_hex_str_val`).
- A present but empty numeric attribute is 0, not the default (pugixml `as_int`): `styleID=""`
  is style 0, `fontSize=""` is 0.
- Huge: a style's keyword text of any length is passed through unchanged.

## Fixtures (M4a)

`STYLE-01` every style of the `cpp`, `python`, `xml`, `json`, `bash` and `sql` lexers
reads back from the view (`SCI_STYLEGETFORE`/`BACK`/`BOLD`/`ITALIC`) as the file says, in both
appearances; `STYLE-02` the keyword sets a C++ view receives, set by set (the remapping of
STYLE-LEX-3); `STYLE-03` a styles file without the language's `<LexerType>`; `STYLE-04` font
mapping and size scaling; `STYLE-05` the edge-case colours; snapshots of the six languages in
both appearances.

Markdown is not among them: Notepad++ v8.9.9 has no built-in Markdown language. It is absent
from `langs.model.xml`, `stylers.model.xml` and `_langNameInfoArray`, and ships as a user-defined
language, which is M4. A `.md` file is plain text in M4a.
