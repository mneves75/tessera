# 02 — User-defined languages (M4: read and write)

Owner of the format in Notepad++ v8.9.9: `NppParameters::feedUserLang` and the functions it calls
(`Parameters.cpp:4352–4412`, `:5141–5273`, `:5463–5525`; reader), `insertUserLang2Tree`
(`Parameters.cpp:9046–9142`) driven by `writeDefaultUDL` and `writeNonDefaultUDL` (`:4619–4712`;
writer), and `NppXml::loadFileUDL` and `saveFileUDL` (`NppXml.h:101–125`). The model is
`UserLangContainer` (`Parameters.h:1032–1130`). Tessera's port is `npp_core::udl`; the cited
tests are in `crates/npp_core/src/udl/tests.rs`. The app reads them (`tessera::udls`) and
highlights with them (`setUserLexer`, LexUser) in `tessera::highlight`.

## Location

`<settings>/userDefineLang.xml` is read first, then every `*.xml` in `<settings>/userDefineLangs/`
(`Parameters.cpp:1570–1615`). The two shipped files are `markdown._preinstalled.udl.xml` and
`markdown._preinstalled_DM.udl.xml` (`PowerEditor/bin/userDefineLangs/`). No default
`userDefineLang.xml` ships.

- UDL-LOC-1. Tessera reads `userDefineLang.xml`, then each `*.xml` of `userDefineLangs/` sorted
  by name (Explorer's order), from its settings folder, at most 30 languages in all
  (`NB_MAX_USER_LANG`). Every file is read through the settings door (`03-editing.md`, "The
  settings door"), which opens without waiting and judges the handle, so a FIFO is never waited
  on. A file that is not a UDL file is logged and skipped. One the door refuses is skipped and
  named in the first window's notice (`udl_reads_are_bounded`): a link, a file that is not
  regular, or one over 16 MiB (counted while reading).
  `md_coloured_by_udl`, `udl_extension_wins` and `udl_items_set_their_language` are the app's
  tests.
- UDL-LOC-2. When `userDefineLangs/` does not exist it is made with the two shipped Markdown
  UDLs in it, as Notepad++'s installer puts them in the user folder; a file the user deletes
  later stays deleted. They are seeded only into a folder start-up made, and only where no
  entry is, by the settings door's seed (`seeding_needs_a_folder_it_made`).
- UDL-LOC-3. Language > User Defined Language > Open User Defined Language folder...
  (`IDM_LANG_OPENUDLDIR`, `NppCommands.cpp:4024–4029`) opens that folder in the Finder, as
  `ShellExecute(L"open")` opens it in Explorer.
- UDL-LEX-1. A document whose language is `L_USER` with a UDL name is lexed by LexUser set up
  from the first UDL of that name (`setUserLexer`, `ScintillaEditView.cpp:1096–1208`, as the
  `L_USER` case resolves it, `:1880–1886`); the document keeps the name beside its language
  (`Buffer::_userLangExt`). "User-Defined" with no name lexes nothing.

## Schema (as v8.9.9 writes it)

```xml
<?xml version="1.0" encoding="UTF-8"?>
<NotepadPlus>
    <UserLang name="Markdown (preinstalled)" ext="md markdown" udlVersion="2.1">
        <Settings>
            <Global caseIgnored="yes" allowFoldOfComments="no" foldCompact="no" forcePureLC="2" decimalSeparator="0" />
            <Prefix Keywords1="yes" … Keywords8="no" />
        </Settings>
        <KeywordLists>
            <Keywords name="Comments">00# 01 02((EOL)) 03&lt;!-- 04--&gt;</Keywords>
            <Keywords name="Numbers, prefix1" />
            …28 lists in SCE_USER_KWLIST order…
        </KeywordLists>
        <Styles>
            <WordsStyle name="DEFAULT" fgColor="333333" bgColor="FFFFFF" colorStyle="0" fontStyle="0" nesting="0" />
            …24 styles…
        </Styles>
    </UserLang>
</NotepadPlus>
```

## Reading

- UDL-READ-1. A file that is not readable XML, or has no `<NotepadPlus>`, gives nothing
  (`Parameters.cpp:1579–1615`, `:2896–2906`): `read` returns `None`. A file whose languages all
  fail is forgotten (`:1589–1597`); `read` returns it with no languages and the caller drops it.
  Empty, malformed, too large and too deep files are all `None` (`bad_input`).
- UDL-READ-2. Each `<UserLang>` child of the root is read in order. An empty or missing `name`
  skips the entry without counting it. At most `NB_MAX_USER_LANG` = 30 languages are read across
  all files (`NppConstants.h:338`, `Parameters.cpp:4356–4358`), so `read` takes the number already
  loaded (`bad_input`).
- UDL-READ-3. A language without `Settings`, `KeywordLists` or `Styles` is dropped whole
  (`:4376–4392`, `:4406–4409`) (`bad_input`).
- UDL-READ-4. Duplicate names are not refused: both are kept, and a lookup by name returns the
  first (`getULCFromName`, `:2069–2079`) (`duplicate_names`).
- UDL-READ-5. `name`, `ext` and `udlVersion` are kept as written. `darkModeTheme` is true only
  when it is `yes` (`:4360–4371`).
- UDL-READ-6. A boolean is `yes` or `no`; anything else, including another case, is `false`
  (`getBoolAttribute`, `:719–730`). `forcePureLC`, `decimalSeparator`, `colorStyle`, `fontStyle`,
  `fontSize` and `nesting` are read by pugixml's `as_int` (`pugixml.cpp:4624–4709`):
  - leading whitespace, a sign and `0x` for hex are accepted;
  - digits run up to the first other character;
  - the value clamps to the 32-bit range, and no digits gives 0;
  - a missing attribute takes the default: 0 for the Global values, 3 for `colorStyle`, −1 for
    `fontStyle` and `fontSize`, 0 for `nesting` (`:5146–5152`, `:5504–5516`).

  Tested by `settings_attributes` and `words_styles`.

## Settings

- UDL-SET-1. `Global` gives `caseIgnored`, `allowFoldOfComments`, `forcePureLC`,
  `decimalSeparator` and `foldCompact`; without `Global` all stay false or 0 (`:5141–5152`).
- UDL-SET-2. With `udlVersion` `2.0` or `2.1`, `Prefix` gives `Keywords1`–`Keywords8`. With any
  other version, including none, it gives only `words1`–`words4`, for the first four groups
  (`:5154–5174`) (`settings_attributes`).

## Keyword lists

- UDL-KW-1. A list's value is the first child node pugixml keeps under `loadFileUDL`'s flags:
  - a comment gives its text;
  - an element gives `""`;
  - text that is only spaces, tabs and line ends *as written* is not a node, so `&#32;` is a
    value, and whitespace-only CDATA is a node (`pugixml.cpp:3513–3531`, `:3172–3181`);
  - an empty `<Keywords/>` leaves the list empty (`:5186–5188`, `NppXml.h:101–105`).

  Tested by `keyword_lists`.
- UDL-KW-2. A list name selects one of the 28 slots by the names in `GlobalMappers`
  (`UserDefineDialog.h:63–121`), the old names included: `Operators`, `Folder+`, `Folder-`,
  `Words1`–`Words4`, `Numbers, additional`, `Numbers, prefixes`, `Numbers, extras with
  prefixes`, `Numbers, suffixes`. An unknown name is ignored, and a later list replaces an
  earlier one in the same slot (`:5240–5253`) (`keyword_lists`).
- UDL-KW-3. A value of 30720 bytes or more (`max_char`, `NppConstants.h:360`) is stored as
  "imported string too long, needs to be < max_char(30720)" (`:5245–5252`) (`keyword_lists`).
- UDL-KW-4. With no `udlVersion`, a `Delimiters` value is the pre-2.0 six-character form and is
  rewritten (`:5191–5205`). Characters 1–3 open delimiters 1–3 at `00`, `03` and `06`;
  characters 4–6 close them at `02`, `05` and `08`; `0` means none. The rest of the 24 slots are
  added empty (`pre_2_0_lists_are_rewritten`).
- UDL-KW-5. At any version, a list named `Comment` (singular) is rewritten into `Comments`
  (`:5206–5237`): `0` becomes `00`, `1` becomes `03`, `2` becomes `04`, then ` 01 02` is
  appended (`pre_2_0_lists_are_rewritten`).
- UDL-KW-6. Lists are stored encoded and written back as stored. LexUser decodes them
  (`LexUser.cxx:1401–1440`); `comments`, `delimiters`, `prefixed` and `sub_group` port that
  decoding (`GenerateVector` and `SubGroup`, `LexUser.cxx:623–751`). Tested by
  `encoded_comments_and_delimiters`.
  - **Entries.** An entry starts at a two-digit prefix that begins the list or follows a space,
    and is not followed by a space. It ends at the next space outside `((…))`.
  - **Comment slots.** `Comments` uses `00` line open, `01` line continue, `02` line close,
    `03` block open and `04` block close.
  - **Delimiter slots.** `Delimiters` gives delimiter *n* (0–7) the prefixes 3*n* (open),
    3*n*+1 (escape) and 3*n*+2 (close).
  - **Padding.** Continue, line close, block close, escape and close are padded with empty
    entries to the count of their open.
  - **Groups.** A `((…))` group splits at spaces. Inside a group, `EOL` stands for CRLF, LF and
    CR; outside a group, `EOL` is the literal word.

## Styles

- UDL-STY-1. A `WordsStyle` counts when its `name` is one of the 24 style names or an old one:
  `FOLDEROPEN`, `FOLDERCLOSE`, `KEYWORD1`–`KEYWORD4`, `COMMENT`, `COMMENT LINE`, `NUMBER`,
  `OPERATOR`, `DELIMINER1`–`DELIMINER3` (`UserDefineDialog.h:126–170`). It is stored under the
  2.1 name. The first entry for an id wins (`:5258–5273`, `:5465–5471`) (`words_styles`).
- UDL-STY-2. `fgColor` and `bgColor` are `strtol` in base 16 on Windows' 32-bit `long`
  (`hexStrVal`, `:658–673`):
  - empty is 0;
  - no digits, or anything after them, is −1;
  - out of range is `0x7FFFFFFF` or `0x80000000`;
  - a missing colour is −1 (`STYLE_NOT_USED`).

  The model keeps the value as `0xRRGGBB` with the high byte `strtol` left (`words_styles`).
- UDL-STY-3. An empty `fontName` reads as no font (the writer omits both). Ids the file lacks
  are added after the read ones, in id order, black on white (`Parameters.h:383–390`,
  `:4394–4400`) (`words_styles`).
- UDL-STY-4. `nesting` is the `SCE_USER_MASK_NESTING_*` bit set (`SciLexer.h:2458–2485`); the
  shipped `DELIMITERS4` = 65600 nests KEYWORDS7 and DELIMITERS7 (`shipped_udls_round_trip`).

## Writing

- UDL-WRITE-1. A write replaces the first `<NotepadPlus>` with a new one built from the model and
  appended last (`:4634–4647`, `:4690–4704`). Everything inside the old root is dropped:
  - comments;
  - unknown elements and attributes;
  - lists and styles with unknown names.

  The top-level nodes outside it keep their order before the new root: the XML declaration,
  comments and other top-level elements, which pugixml accepts beside `<NotepadPlus>`
  (`Parameters.cpp:2901` picks the first one named so). A second `<NotepadPlus>` is such an
  element, so after a write it comes first and is the one read next time. Text between
  top-level elements is dropped (`pugixml.cpp:3535`). `format_no_declaration` only stops pugixml adding a declaration; an existing one is
  written with the rest of the document (`pugixml.cpp:7921–7929`). Processing instructions and
  DOCTYPE are not loaded, so they are gone too (`unknown_xml_kept_and_dropped`).
- UDL-WRITE-2. Fixed values, so a first write is not the identity (`first_write_is_not_identity`):
  - `udlVersion` is always `2.1`;
  - `darkModeTheme="yes"` appears only when true;
  - every boolean is `yes` or `no`;
  - all 28 lists are written under their 2.1 names;
  - the styles are written in model order;
  - colours are six hex digits of the low 24 bits (`RGBHEX`, `:702–705`), so an unread colour
    becomes `FFFFFF`;
  - `colorStyle` is omitted when 3;
  - `fontName` is omitted when empty;
  - `fontStyle` −1 is written `0`;
  - `fontSize` is omitted when −1 and written empty when 0 (`:9046–9142`);
  - the bytes are UTF-8: `save_file` defaults to `encoding_auto`, which is UTF-8
    (`pugixml.hpp:1201`, `pugixml.cpp:3675–3687`). **Deviation:** Notepad++ keeps an existing
    declaration as it was (`pugixml.cpp:7921–7929`), so a file declared ISO-8859-1 is saved as
    UTF-8 under that declaration and its next read is mojibake. Tessera never writes a declaration
    that disagrees with its bytes: an `encoding` other than UTF-8 (any case) is read and written as
    `encoding="UTF-8"`, so a write then a read gives back the same model
    (`declared_latin1_udl_saves_consistent_utf8`).
- UDL-WRITE-3. `saveFileUDL` turns CRLF and CR into LF in every text and comment value
  (`NppXml.h:107–125`, `:283–308`); attributes are left alone. pugixml's `format_indent`
  (`pugixml.cpp:4145–4450`) sets the layout:
  - four spaces per level;
  - ` />` for an empty element, `<x>text</x>` otherwise. An empty list is an element holding an
    empty text node (`createChildText`, `NppXml.h:239–243`), which pugixml writes as empty
    (`node_output_empty`, `pugixml.cpp:4219–4224`);
  - text escapes `&`, `<`, `>` and controls other than tab, LF and CR;
  - attributes escape `&`, `<`, `"` and every control;
  - controls are written as two-digit decimal references, `&#09;` for example
    (`:1955–1972`, `:4018–4073`).

  `format_save_file_text` opens the file with `"w"` (`pugixml.cpp:7950–7964`), Windows text mode,
  so every line ends in CRLF (`writer_layout_and_escapes`).
- UDL-WRITE-4. The declaration depends on the save path. `saveFileUDL` passes
  `format_no_declaration` (`NppXml.h:107–125`), so pugixml never adds one; only a declaration node
  already in the document is written (`pugixml.cpp:7921–7929`). Tested by
  `declaration_by_save_path`.
  - **New document.** Export (`exportUDLToFile`, `Parameters.cpp:4437–4452`) and a
    `userDefineLang.xml` that did not load (`writeDefaultUDL`, `:4625–4630`) build a new
    document with `createNewDeclaration` (`:4447`, `:4628`; `NppXml.h:221–225`). It starts
    `<?xml version="1.0" encoding="UTF-8"?>`. `UdlFile::new()` is that document; an export is
    `UdlFile::new()` with the one language.
  - **Loaded file.** A file Notepad++ loaded is rewritten in its own document (`:4634–4647`,
    `:4690–4704`). It was loaded with `parse_declaration` (`NppXml.h:101–105`), so it keeps its
    declaration with every pseudo-attribute as written. A file loaded without one is saved
    without one, as UTF-8, which pugixml reads by default; no mismatch is possible.
  - **Loaded declaration naming another encoding.** Only this case is rewritten to UTF-8 (the
    deviation in UDL-WRITE-2).
- UDL-WRITE-5. Round trip means model equality: the shipped files read, write and read back to an
  equal model, and a second write is byte-identical to the first (`shipped_udls_round_trip`).
  Byte equality with Notepad++'s own output needs a Windows oracle. Because both models come
  from the same reader, the light file is also checked against an expected model that
  `tools/gen_udl_expected.py` derives with Python's ElementTree and upstream's name tables:
  all 28 lists and 24 styles (`shipped_light_udl_matches_independent_model`; `--check` runs in
  `init.sh`).

## Which language a file gets

- UDL-EXT-1. The UDL step of LANG-EXT-1 ([langs.md](langs.md)) is
  `getUserDefinedLangNameFromExt` (`Parameters.cpp:2020–2055`, called at `Buffer.cpp:319`), run
  before langs.xml's extensions (`udl_extension_wins`):
  - **Splitting.** Each language's `ext` splits at whitespace (`cutString`, `:806–829`).
  - **Matching.** A word matches the extension ignoring ASCII case (`_wcsicmp`). It also matches
    the whole file name when the name contains a dot.
  - **Mode.** The first match whose `darkModeTheme` equals the current mode wins. Otherwise the
    last match wins.
  - **Result.** The result is a name, so a duplicate name resolves to its first language.
  - **No extension.** A file with no extension skips both lookups.
  - **Only on a name.** The lookup runs when a file gets a name (`Buffer.cpp:319` is its only
    caller), so a change of appearance keeps an open document's UDL, as in Notepad++.
  - **Interface.** `detect` takes the built-in lookup as a closure and leaves LANG-NAME-1 and
    LANG-HEAD-1 to the caller.

## Tessera's limits and gaps

- **Resource limits.** Notepad++ has neither: a file over 16 MiB or nested deeper than 64 elements
  is refused (`bad_input`). These are the same `MAX_FILE_BYTES` and `MAX_DEPTH` as EDIT-AC-1.
- **Encoding detection** is pugixml's, as in EDIT-AC-1: BOMs, UTF-16 and UTF-32 by zero bytes,
  and a declared ISO-8859-1 or Latin1 (`encodings`).
- **XML strictness.** roxmltree is stricter than pugixml. It refuses undefined entities, a bare
  `&` and a DOCTYPE, which pugixml accepts. roxmltree also wants one root: `read` parses the text
  after the declaration inside a wrapper element, so several top-level elements and text between
  them read as pugixml reads them (`top_level_siblings_are_kept_in_place`).
- **Kept top-level elements** are written as their source text with LF line ends, not
  re-serialised. pugixml re-serialises them, re-escaping text, indenting, and dropping
  processing instructions and whitespace-only text. The content is the same; the bytes can
  differ.
- **Line ends and attribute whitespace.** Notepad++ loads without `parse_eol` or
  `parse_wconv_attribute`, so CRs stay in list text and tabs or line ends stay in attributes until
  the next save. roxmltree turns them into LF and spaces (`line_ends_and_attribute_whitespace`).
  Character references keep them in both. This changes a list only between load and save, and
  `ext` only where whitespace splits it anyway.
- **CDATA.** roxmltree merges CDATA with neighbouring text, so a list whose first child is text
  followed by CDATA reads both. pugixml reads only the text.
- **Declared encoding.** See UDL-WRITE-2: a non-UTF-8 declaration is rewritten to UTF-8.
- **Short old-style `Delimiters`.** Under six characters, Notepad++ reads past the value;
  Tessera takes a missing character as `0`.
