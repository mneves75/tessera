use super::*;

const LIGHT: &[u8] =
    include_bytes!("../../tests/fixtures/userDefineLangs/markdown._preinstalled.udl.xml");
const DARK: &[u8] =
    include_bytes!("../../tests/fixtures/userDefineLangs/markdown._preinstalled_DM.udl.xml");

fn one(xml: &str) -> UserLang {
    let mut file = read(xml.as_bytes(), 0).expect("readable");
    assert_eq!(file.langs.len(), 1, "{xml}");
    file.langs.remove(0)
}

/// A `UserLang` with the three required children around `inner`.
fn lang_xml(attributes: &str, inner: &str) -> String {
    format!(
        "<NotepadPlus><UserLang {attributes}><Settings/><KeywordLists/><Styles/>{inner}</UserLang></NotepadPlus>"
    )
}

fn lists_xml(version: &str, lists: &str) -> UserLang {
    one(&format!(
        r#"<NotepadPlus><UserLang name="L" udlVersion="{version}"><Settings/><KeywordLists>{lists}</KeywordLists><Styles/></UserLang></NotepadPlus>"#
    ))
}

fn styles_xml(styles: &str) -> UserLang {
    one(&format!(
        r#"<NotepadPlus><UserLang name="L"><Settings/><KeywordLists/><Styles>{styles}</Styles></UserLang></NotepadPlus>"#
    ))
}

fn tokens(entries: &[&[&str]]) -> Vec<Vec<String>> {
    entries
        .iter()
        .map(|e| e.iter().map(|t| (*t).to_owned()).collect())
        .collect()
}

#[test]
fn shipped_udls_round_trip() {
    for bytes in [LIGHT, DARK] {
        let file = read(bytes, 0).expect("shipped file reads");
        let written = write(&file);
        let again = read(written.as_bytes(), 0).expect("written file reads");
        assert_eq!(again, file);
        assert_eq!(write(&again), written);
    }

    // Values read by hand from the light file.
    let file = read(LIGHT, 0).expect("light");
    assert_eq!(
        file.kept[0],
        Kept::Declaration(vec![
            ("version".into(), "1.0".into()),
            ("encoding".into(), "UTF-8".into())
        ])
    );
    let Kept::Comment(comment) = &file.kept[1] else {
        panic!("license comment kept: {:?}", file.kept);
    };
    assert!(comment.starts_with("//\nMarkdown-plus-plus is a project"));
    assert!(comment.ends_with("LICENSE.txt\n//"));
    assert_eq!(file.kept.len(), 2);

    let md = &file.langs[0];
    assert_eq!(file.langs.len(), 1);
    assert_eq!(md.name, "Markdown (preinstalled)");
    assert_eq!(md.ext, "md markdown");
    assert_eq!(md.udl_version, "2.1");
    assert!(!md.dark_mode_theme);
    assert!(md.case_ignored && !md.allow_fold_of_comments && !md.fold_compact);
    assert_eq!((md.force_pure_lc, md.decimal_separator), (2, 0));
    assert_eq!(md.prefix, [true, true, true, true, true, true, true, false]);
    assert_eq!(md.lists[0], "00# 01 02((EOL)) 03<!-- 04-->");
    assert_eq!(md.lists[1], "");
    assert_eq!((md.lists[5].as_str(), md.lists[6].as_str()), (".", "."));
    assert!(md.lists[8].starts_with(r"< > \< \> \\ \` \* \_"));
    assert_eq!(md.lists[9], "- + :- :-- :--- :");
    assert_eq!(md.lists[20], "==== ----");
    assert_eq!(md.lists[26], "");
    assert!(md.lists[27].starts_with(r"00![ 00[ 01\ 02] 02] 03``` 03` 03~~~ 04\ 05```"));
    assert!(md.lists[27].ends_with("20((EOL *)) 21 22 23"));

    let ids: Vec<u8> = md.styles.iter().map(|s| s.id).collect();
    assert_eq!(ids, (0..24).collect::<Vec<u8>>());
    let line = &md.styles[2];
    assert_eq!(
        (line.fg, line.bg, line.color_style),
        (0xFF8000, 0xFFFFFF, 1)
    );
    assert_eq!(
        (line.font_name.as_str(), line.font_style, line.font_size),
        ("", 1, -1)
    );
    assert_eq!(md.styles[0].color_style, 0);
    // DELIMITERS4 nests KEYWORDS7 and DELIMITERS7; DELIMITERS5 nests KEYWORDS6 and DELIMITERS6.
    assert_eq!(md.styles[19].nesting, 0x10000 | 0x40);
    assert_eq!(md.styles[20].nesting, 0x8000 | 0x20);

    let dark = &read(DARK, 0).expect("dark").langs[0];
    assert_eq!(dark.name, "Markdown (preinstalled dark mode)");
    assert!(dark.dark_mode_theme);
    assert_eq!((dark.styles[0].fg, dark.styles[0].bg), (0xDCDCCC, 0x3F3F3F));
    assert_eq!(dark.styles[19].fg, 0xE3CEAB);
    assert_eq!(dark.lists, md.lists);
}

#[test]
fn writer_names_are_the_shipped_order() {
    let text = String::from_utf8_lossy(LIGHT);
    let names: Vec<&str> = text
        .split("<Keywords name=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .collect();
    assert_eq!(names, LIST_NAMES);
    let styles: Vec<&str> = text
        .split("<WordsStyle name=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .collect();
    assert_eq!(styles, STYLE_NAMES);
}

#[test]
fn writer_layout_and_escapes() {
    let mut lists: [String; LISTS] = Default::default();
    lists[0] = "a&b<c>d\u{1}\te\r\nf\rg".into();
    let file = UdlFile {
        kept: vec![
            Kept::Comment("x--y-".into()),
            Kept::Declaration(vec![("version".into(), "1.0".into())]),
        ],
        langs: vec![UserLang {
            name: "A&<\"'>\t".into(),
            ext: "x".into(),
            udl_version: String::new(),
            dark_mode_theme: true,
            case_ignored: true,
            allow_fold_of_comments: false,
            fold_compact: true,
            force_pure_lc: 1,
            decimal_separator: 2,
            prefix: [true, false, false, false, false, false, false, true],
            lists,
            styles: vec![
                Style {
                    id: 0,
                    fg: NOT_USED,
                    bg: 0xAB,
                    color_style: 0,
                    font_name: "Courier".into(),
                    font_style: -1,
                    font_size: 0,
                    nesting: 65600,
                },
                Style {
                    id: 23,
                    fg: 0x7FFF_FFFF,
                    bg: 0x12_3456,
                    color_style: 3,
                    font_name: String::new(),
                    font_style: 5,
                    font_size: 12,
                    nesting: -1,
                },
            ],
            unset: false,
        }],
    };
    let mut expected = String::from(
        "<!--x- -y- -->
<?xml version=\"1.0\"?>
<NotepadPlus>
    <UserLang name=\"A&amp;&lt;&quot;'>&#09;\" ext=\"x\" darkModeTheme=\"yes\" udlVersion=\"2.1\">
        <Settings>
            <Global caseIgnored=\"yes\" allowFoldOfComments=\"no\" foldCompact=\"yes\" forcePureLC=\"1\" decimalSeparator=\"2\" />
            <Prefix Keywords1=\"yes\" Keywords2=\"no\" Keywords3=\"no\" Keywords4=\"no\" Keywords5=\"no\" Keywords6=\"no\" Keywords7=\"no\" Keywords8=\"yes\" />
        </Settings>
        <KeywordLists>
            <Keywords name=\"Comments\">a&amp;b&lt;c&gt;d&#01;\te
f
g</Keywords>
",
    );
    for name in &LIST_NAMES[1..] {
        expected.push_str(&format!("            <Keywords name=\"{name}\" />\n"));
    }
    expected.push_str(
        "        </KeywordLists>
        <Styles>
            <WordsStyle name=\"DEFAULT\" fgColor=\"FFFFFF\" bgColor=\"0000AB\" colorStyle=\"0\" fontName=\"Courier\" fontStyle=\"0\" fontSize=\"\" nesting=\"65600\" />
            <WordsStyle name=\"DELIMITERS8\" fgColor=\"FFFFFF\" bgColor=\"123456\" fontStyle=\"5\" fontSize=\"12\" nesting=\"-1\" />
        </Styles>
    </UserLang>
</NotepadPlus>
",
    );
    assert_eq!(write(&file), expected.replace('\n', "\r\n"));

    assert_eq!(
        write(&UdlFile::new()),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<NotepadPlus />\r\n"
    );
}

#[test]
fn first_write_is_not_identity() {
    // udlVersion is always 2.1, a missing fontStyle becomes 0, a colour that did not read becomes
    // FFFFFF, an empty fontName is dropped, and the stored name becomes the 2.1 name.
    let before = one(&lang_xml(r#"name="L" udlVersion="2.0""#, ""));
    let file = UdlFile {
        kept: Vec::new(),
        langs: vec![styles_xml(
            r#"<WordsStyle name="COMMENT LINE" fgColor="zz" fontName=""/>"#,
        )],
    };
    let after = read(write(&file).as_bytes(), 0)
        .expect("rewritten")
        .langs
        .remove(0);
    let (style, rewritten) = (&file.langs[0].styles[0], &after.styles[0]);
    assert_eq!((style.id, style.fg, style.font_style), (2, NOT_USED, -1));
    assert_eq!(
        (rewritten.id, rewritten.fg, rewritten.font_style),
        (2, 0xFFFFFF, 0)
    );
    assert_eq!(after.udl_version, "2.1");
    assert!(write(&file).contains("<WordsStyle name=\"LINE COMMENTS\" fgColor=\"FFFFFF\""));

    let rewritten = read(
        write(&UdlFile {
            kept: Vec::new(),
            langs: vec![before.clone()],
        })
        .as_bytes(),
        0,
    )
    .expect("rewritten")
    .langs
    .remove(0);
    assert_eq!(
        (before.udl_version.as_str(), rewritten.udl_version.as_str()),
        ("2.0", "2.1")
    );
}

#[test]
fn unknown_xml_kept_and_dropped() {
    let xml = r#"<?xml version="1.0"?>
<!--before-->
<NotepadPlus>
    <!--inside-->
    <Extra a="1"/>
    <UserLang name="L" ext="x" custom="1">
        <Settings><Global caseIgnored="yes" other="1"/><Unknown/></Settings>
        <KeywordLists><Keywords name="Nope">a</Keywords><Keywords name="Keywords1">k</Keywords></KeywordLists>
        <Styles><WordsStyle name="NOPE" fgColor="111111"/><WordsStyle name="" fgColor="222222"/></Styles>
        <More/>
    </UserLang>
    <Other name="x"/>
</NotepadPlus>
<!--after-->
"#;
    let file = read(xml.as_bytes(), 0).expect("readable");
    assert_eq!(
        file.kept,
        vec![
            Kept::Declaration(vec![("version".into(), "1.0".into())]),
            Kept::Comment("before".into()),
            Kept::Comment("after".into()),
        ]
    );
    let out = write(&file);
    for dropped in [
        "inside", "Extra", "custom", "other", "Unknown", "Nope", "NOPE", "222222", "More", "Other",
    ] {
        assert!(!out.contains(dropped), "{dropped} in {out}");
    }
    // The new root goes after every kept node, so a trailing comment moves before it.
    assert!(out.starts_with(
        "<?xml version=\"1.0\"?>\r\n<!--before-->\r\n<!--after-->\r\n<NotepadPlus>\r\n"
    ));
    assert_eq!(file.langs[0].lists[19], "k");
    assert!(file.langs[0].case_ignored);
}

#[test]
fn settings_attributes() {
    let lang = one(&format!(
        "<NotepadPlus><UserLang name=\"L\" udlVersion=\"2.1\" darkModeTheme=\"YES\"><Settings>{}{}</Settings><KeywordLists/><Styles/></UserLang></NotepadPlus>",
        r#"<Global caseIgnored="Yes" allowFoldOfComments="yes" foldCompact="yes" forcePureLC=" 7x" decimalSeparator="0x1F"/>"#,
        r#"<Prefix Keywords2="yes" Keywords8="yes" words1="yes"/>"#
    ));
    assert!(!lang.dark_mode_theme && !lang.case_ignored);
    assert!(lang.allow_fold_of_comments && lang.fold_compact);
    assert_eq!((lang.force_pure_lc, lang.decimal_separator), (7, 31));
    assert_eq!(
        lang.prefix,
        [false, true, false, false, false, false, false, true]
    );

    // Before 2.0 the prefix flags are words1 to words4, and only four.
    let old = one(&format!(
        "<NotepadPlus><UserLang name=\"L\" udlVersion=\"1.9\"><Settings>{}</Settings><KeywordLists/><Styles/></UserLang></NotepadPlus>",
        r#"<Prefix words1="yes" words3="yes" Keywords2="yes"/>"#
    ));
    assert_eq!(
        old.prefix,
        [true, false, true, false, false, false, false, false]
    );
    // 2.0 reads the 2.1 names.
    let two = one(&format!(
        "<NotepadPlus><UserLang name=\"L\" udlVersion=\"2.0\"><Settings>{}</Settings><KeywordLists/><Styles/></UserLang></NotepadPlus>",
        r#"<Prefix words1="yes" Keywords2="yes"/>"#
    ));
    assert_eq!(
        two.prefix,
        [false, true, false, false, false, false, false, false]
    );

    // pugixml's as_int: no digits is 0, too large clamps, a missing attribute is the default.
    for (value, expected) in [
        ("abc", 0),
        ("", 0),
        ("-12", -12),
        ("+3", 3),
        ("99999999999", i32::MAX),
        ("-99999999999", i32::MIN),
        ("0xFFFFFFFFF", i32::MAX),
        ("2147483647", i32::MAX),
        ("-2147483648", i32::MIN),
    ] {
        let lang = one(&format!(
            r#"<NotepadPlus><UserLang name="L"><Settings><Global forcePureLC="{value}"/></Settings><KeywordLists/><Styles/></UserLang></NotepadPlus>"#
        ));
        assert_eq!(lang.force_pure_lc, expected, "{value:?}");
    }
    let bare = one(&lang_xml(r#"name="L""#, ""));
    assert_eq!(
        (bare.force_pure_lc, bare.decimal_separator, bare.prefix),
        (0, 0, [false; 8])
    );
}

#[test]
fn keyword_lists() {
    // The value is the first child pugixml keeps: a comment's text, "" for an element; text that
    // is only whitespace is not a node.
    let lang = lists_xml(
        "2.1",
        r#"<Keywords name="Keywords8"><!--c-->x</Keywords>
           <Keywords name="Keywords2"><b/>x</Keywords>
           <Keywords name="Keywords3">  <!--d--></Keywords>
           <Keywords name="Keywords4"> a &amp; b </Keywords>
           <Keywords name="Keywords5">   </Keywords>
           <Keywords name="Keywords6"></Keywords>
           <Keywords name="Keywords7"><![CDATA[<x>]]></Keywords>
           <Keywords>orphan</Keywords>
           <Keywords name="Words1">old</Keywords>
           <Keywords name="Operators">o</Keywords>
           <Keywords name="Operators1">o1</Keywords>
           <Keywords name="Folder+">f</Keywords>
           <Keywords name="Numbers, prefixes">p</Keywords>"#,
    );
    assert_eq!(lang.lists[19], "old");
    assert_eq!(lang.lists[26], "c");
    assert_eq!(lang.lists[20], "");
    assert_eq!(lang.lists[21], "d");
    assert_eq!(lang.lists[22], " a & b ");
    assert_eq!(lang.lists[23], "");
    assert_eq!(lang.lists[24], "");
    assert_eq!(lang.lists[25], "<x>");
    assert_eq!(lang.lists[8], "o1");
    assert_eq!(lang.lists[10], "f");
    assert_eq!(lang.lists[2], "p");

    // pugixml skips whitespace as written, before references are decoded, and only up to the
    // next markup; whitespace-only CDATA is a node (pugixml.cpp:3513-3531, :3172-3181).
    let lang = lists_xml(
        "2.1",
        r#"<Keywords name="Keywords1">old</Keywords><Keywords name="Keywords1">&#32;</Keywords>
           <Keywords name="Keywords2">old</Keywords><Keywords name="Keywords2"><![CDATA[ ]]></Keywords>
           <Keywords name="Keywords3">old</Keywords><Keywords name="Keywords3">&#9;&#10;</Keywords>
           <Keywords name="Keywords4">old</Keywords><Keywords name="Keywords4"> &#32; </Keywords>
           <Keywords name="Keywords5">old</Keywords><Keywords name="Keywords5"> </Keywords>"#,
    );
    assert_eq!(lang.lists[19], " ");
    assert_eq!(lang.lists[20], " ");
    assert_eq!(lang.lists[21], "\t\n");
    assert_eq!(lang.lists[22], "   ");
    assert_eq!(lang.lists[23], "old");

    // A later list of the same name replaces the earlier one.
    let lang = lists_xml(
        "2.1",
        r#"<Keywords name="Keywords1">a</Keywords><Keywords name="Keywords1">b</Keywords>"#,
    );
    assert_eq!(lang.lists[19], "b");

    // max_char: 30720 bytes or more is replaced.
    let long = |n: usize| {
        lists_xml(
            "2.1",
            &format!(r#"<Keywords name="Keywords1">{}</Keywords>"#, "a".repeat(n)),
        )
        .lists[19]
            .clone()
    };
    assert_eq!(long(30719).len(), 30719);
    assert_eq!(long(30720), LIST_TOO_LONG);
}

#[test]
fn pre_2_0_lists_are_rewritten() {
    // The six-character Delimiters: opens 1-3, then closes 1-3, 0 for none.
    let lang = lists_xml("", r#"<Keywords name="Delimiters">"'0"'0</Keywords>"#);
    assert_eq!(
        lang.lists[27],
        "00\" 01 02\" 03' 04 05' 06 07 08 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23"
    );
    let lang = lists_xml("", r#"<Keywords name="Delimiters">abc123</Keywords>"#);
    assert_eq!(
        lang.lists[27],
        "00a 01 021 03b 04 052 06c 07 083 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23"
    );
    // Tessera's choice where Notepad++ reads past the end: a missing character is none.
    let lang = lists_xml("", r#"<Keywords name="Delimiters">a</Keywords>"#);
    assert_eq!(
        lang.lists[27],
        "00a 01 02 03 04 05 06 07 08 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23"
    );
    // With a version the list is taken as written.
    let lang = lists_xml("2.0", r#"<Keywords name="Delimiters">"'0"'0</Keywords>"#);
    assert_eq!(lang.lists[27], "\"'0\"'0");

    // The singular Comment list, at any version: 0 line, 1 block open, 2 block close.
    let lang = lists_xml("2.1", r#"<Keywords name="Comment">0// 1/* 2*/</Keywords>"#);
    assert_eq!(lang.lists[0], "00// 03/* 04*/ 01 02");
    let lang = lists_xml("", r#"<Keywords name="Comment">0# 0; 1{ 2}</Keywords>"#);
    assert_eq!(lang.lists[0], "00# 00; 03{ 04} 01 02");
}

#[test]
fn words_styles() {
    let lang = styles_xml(
        r#"<WordsStyle name="KEYWORDS2" fgColor="ff8000" bgColor="" colorStyle="2" fontName="Mono" fontStyle="7" fontSize="0" nesting="1024"/>
           <WordsStyle name="KEYWORDS2" fgColor="000001"/>
           <WordsStyle name="KEYWORD1" fgColor=" 1f"/>
           <WordsStyle name="COMMENT LINE" fgColor="1f " bgColor="0x10"/>
           <WordsStyle name="DELIMINER3" fgColor="FFFFFFFF" bgColor="-1"/>
           <WordsStyle name="FOLDERCLOSE" fgColor="0x" bgColor="-80000001"/>"#,
    );
    let ids: Vec<u8> = lang.styles.iter().map(|s| s.id).collect();
    let mut expected = vec![5, 4, 2, 18, 13];
    expected.extend((0..24).filter(|id| ![5, 4, 2, 18, 13].contains(id)));
    assert_eq!(ids, expected);

    let first = &lang.styles[0];
    assert_eq!(
        (
            first.fg,
            first.bg,
            first.color_style,
            first.font_name.as_str()
        ),
        (0xFF8000, 0, 2, "Mono")
    );
    assert_eq!(
        (first.font_style, first.font_size, first.nesting),
        (7, 0, 1024)
    );
    assert_eq!(lang.styles[1].fg, 0x1F);
    assert_eq!((lang.styles[2].fg, lang.styles[2].bg), (NOT_USED, 0x10));
    assert_eq!(
        (lang.styles[3].fg, lang.styles[3].bg),
        (0x7FFF_FFFF, NOT_USED)
    );
    assert_eq!(
        (lang.styles[4].fg, lang.styles[4].bg),
        (NOT_USED, 0x8000_0000)
    );
    // Unread attributes take addStyler's defaults.
    let bare = &lang.styles[1];
    assert_eq!(
        (
            bare.bg,
            bare.color_style,
            bare.font_style,
            bare.font_size,
            bare.nesting
        ),
        (NOT_USED, 3, -1, -1, 0)
    );
    // Missing ids get black on white.
    let filled = &lang.styles[5];
    assert_eq!(
        (filled.id, filled.fg, filled.bg, filled.color_style),
        (0, 0, 0xFFFFFF, 3)
    );
    assert_eq!((filled.font_style, filled.font_size), (-1, -1));
}

#[test]
fn encoded_comments_and_delimiters() {
    let md = &read(LIGHT, 0).expect("light").langs[0];
    let [
        line_open,
        line_continue,
        line_close,
        block_open,
        block_close,
    ] = comments(&md.lists[0]);
    assert_eq!(line_open, tokens(&[&["#"]]));
    assert_eq!(line_continue, tokens(&[&[]]));
    assert_eq!(line_close, tokens(&[&["\r\n", "\n", "\r"]]));
    assert_eq!(block_open, tokens(&[&["<!--"]]));
    assert_eq!(block_close, tokens(&[&["-->"]]));

    let d = delimiters(&md.lists[27]);
    assert_eq!(d[0][0], tokens(&[&["!["], &["["]]));
    assert_eq!(d[0][1], tokens(&[&["\\"], &[]]));
    assert_eq!(d[0][2], tokens(&[&["]"], &["]"]]));
    assert_eq!(d[1][0], tokens(&[&["```"], &["`"], &["~~~"]]));
    assert_eq!(d[1][1], tokens(&[&["\\"], &[], &[]]));
    assert_eq!(
        d[1][2],
        tokens(&[&["```"], &["\r\n", "\n", "\r", "`"], &["~~~"]])
    );
    assert_eq!(d[2][0], tokens(&[&["***"]]));
    assert_eq!(d[2][2], tokens(&[&["\r\n", "\n", "\r", "***"]]));
    assert!(d[7].iter().all(Vec::is_empty));

    // A prefix followed by a space is an empty slot; a word outside (( )) is one token.
    assert_eq!(prefixed("00 01a", *b"00", 0), tokens(&[]));
    assert_eq!(
        prefixed("00EOL 00a b", *b"00", 3),
        tokens(&[&["EOL"], &["a"], &[]])
    );
    assert_eq!(
        prefixed("00((a  b)) 00((c", *b"00", 0),
        tokens(&[&["a", "b"], &["c"]])
    );
    assert_eq!(prefixed("x00a 00", *b"00", 0), tokens(&[]));
    let mut entries = Vec::new();
    sub_group(b"((", false, &mut entries);
    sub_group(b"())", false, &mut entries);
    sub_group(b"a EOL", true, &mut entries);
    assert_eq!(entries, tokens(&[&["())"], &["a", "\r\n", "\n", "\r"]]));
}

#[test]
fn udl_extension_wins() {
    let md = &read(LIGHT, 0).expect("light").langs[0];
    let dark = &read(DARK, 0).expect("dark").langs[0];
    let builtin =
        |ext: &str| (ext.eq_ignore_ascii_case("md") || ext == "c").then(|| ext.to_owned());

    let both = [md.clone(), dark.clone()];
    assert_eq!(
        detect("README.md", &both, false, builtin),
        Detected::User(0)
    );
    assert_eq!(detect("README.MD", &both, true, builtin), Detected::User(1));
    assert_eq!(
        detect("a.markdown", &both, false, builtin),
        Detected::User(0)
    );
    assert_eq!(
        detect("main.c", &both, false, builtin),
        Detected::Builtin("c".to_owned())
    );
    assert_eq!(detect("main.rs", &both, false, builtin), Detected::Text);
    // No extension: neither lookup runs.
    assert_eq!(
        detect("md", &both, false, |_| -> Option<String> {
            panic!("no ext")
        }),
        Detected::Text
    );
    // A space after the dot ends the extension.
    assert_eq!(detect("a.md b", &both, false, builtin), Detected::Text);

    // No UDL in the current mode: the last match, whatever its mode.
    let mut light2 = md.clone();
    light2.name = "Second".into();
    let lights = [md.clone(), light2];
    assert_eq!(detect("x.md", &lights, true, builtin), Detected::User(1));
    assert_eq!(detect("x.md", &lights, false, builtin), Detected::User(0));

    // ext also matches the whole file name when it has a dot.
    let mut whole = md.clone();
    whole.ext = "x\tfoo.cfg".into();
    let named = [whole];
    assert_eq!(detect("foo.cfg", &named, false, builtin), Detected::User(0));
    assert_eq!(detect("bar.cfg", &named, false, builtin), Detected::Text);
}

#[test]
fn duplicate_names() {
    let xml = r#"<NotepadPlus>
        <UserLang name="Same" ext="a"><Settings/><KeywordLists/><Styles/></UserLang>
        <UserLang name="Same" ext="b"><Settings/><KeywordLists><Keywords name="Keywords1">second</Keywords></KeywordLists><Styles/></UserLang>
    </NotepadPlus>"#;
    let langs = read(xml.as_bytes(), 0).expect("readable").langs;
    assert_eq!(langs.len(), 2);
    assert_eq!(find(&langs, "Same").map(|l| l.ext.as_str()), Some("a"));
    // The second claims .b, but the name resolves to the first.
    assert_eq!(
        detect("f.b", &langs, false, |_| None::<()>),
        Detected::User(0)
    );
}

#[test]
fn bad_input() {
    for bad in [
        "",
        "   ",
        "<NotepadPlus><UserLang",
        "<Other/>",
        "not xml",
        "<NotepadPlus></Other>",
    ] {
        assert_eq!(read(bad.as_bytes(), 0), None, "{bad:?}");
    }
    assert_eq!(
        read(b"<NotepadPlus/>", 0),
        Some(UdlFile {
            kept: Vec::new(),
            langs: Vec::new()
        })
    );

    // A language missing a required child is dropped whole; one without a name is skipped.
    let xml = r#"<NotepadPlus>
        <UserLang name="NoStyles"><Settings/><KeywordLists/></UserLang>
        <UserLang name="NoSettings"><KeywordLists/><Styles/></UserLang>
        <UserLang name="NoLists"><Settings/><Styles/></UserLang>
        <UserLang><Settings/><KeywordLists/><Styles/></UserLang>
        <UserLang name=""><Settings/><KeywordLists/><Styles/></UserLang>
        <UserLang name="Kept"><Settings/><KeywordLists/><Styles/></UserLang>
    </NotepadPlus>"#;
    let names: Vec<String> = read(xml.as_bytes(), 0)
        .expect("readable")
        .langs
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(names, ["Kept"]);

    // At most 30 languages across every file; nameless entries do not count.
    let many = |named: usize, nameless: usize| {
        let mut xml = String::from("<NotepadPlus>");
        for _ in 0..nameless {
            xml.push_str("<UserLang><Settings/><KeywordLists/><Styles/></UserLang>");
        }
        for i in 0..named {
            xml.push_str(&format!(
                r#"<UserLang name="L{i}"><Settings/><KeywordLists/><Styles/></UserLang>"#
            ));
        }
        xml + "</NotepadPlus>"
    };
    let count = |xml: &str, loaded| read(xml.as_bytes(), loaded).expect("readable").langs.len();
    assert_eq!(count(&many(31, 0), 0), 30);
    assert_eq!(count(&many(31, 0), 29), 1);
    assert_eq!(count(&many(31, 0), 30), 0);
    assert_eq!(count(&many(1, 40), 29), 1);

    // Size: a file of exactly MAX_FILE_BYTES reads, one more byte does not.
    let base = lang_xml(r#"name="L""#, "");
    let fill = |extra: usize| format!("{base}{}", " ".repeat(MAX_FILE_BYTES - base.len() + extra));
    assert!(read(fill(0).as_bytes(), 0).is_some());
    assert_eq!(read(fill(1).as_bytes(), 0), None);

    // Depth: MAX_DEPTH elements deep counting NotepadPlus.
    let nest = |depth: usize| {
        format!(
            "<NotepadPlus>{}{}</NotepadPlus>",
            "<a>".repeat(depth - 1),
            "</a>".repeat(depth - 1)
        )
    };
    assert!(read(nest(MAX_DEPTH).as_bytes(), 0).is_some());
    assert_eq!(read(nest(MAX_DEPTH + 1).as_bytes(), 0), None);
    let nest_empty = |depth: usize| {
        format!(
            "<NotepadPlus>{}<a/>{}</NotepadPlus>",
            "<a>".repeat(depth - 2),
            "</a>".repeat(depth - 2)
        )
    };
    assert!(read(nest_empty(MAX_DEPTH).as_bytes(), 0).is_some());
    assert_eq!(read(nest_empty(MAX_DEPTH + 1).as_bytes(), 0), None);
    assert_eq!(read(nest(200_000).as_bytes(), 0), None);
}

#[test]
fn line_ends_and_attribute_whitespace() {
    // Notepad++ loads UDL files without EOL or attribute-whitespace normalisation; roxmltree
    // normalises both (recorded in udl.md).
    let lang = one(
        "<NotepadPlus><UserLang name=\"L\" ext=\"md\tmd2\"><Settings/><KeywordLists><Keywords name=\"Keywords1\">a\r\nb\rc</Keywords></KeywordLists><Styles/></UserLang></NotepadPlus>",
    );
    assert_eq!(lang.lists[19], "a\nb\nc");
    assert_eq!(lang.ext, "md md2");
    // Character references survive both.
    let lang = one(
        "<NotepadPlus><UserLang name=\"L\" ext=\"md&#9;x\"><Settings/><KeywordLists><Keywords name=\"Keywords1\">a&#13;&#10;b</Keywords></KeywordLists><Styles/></UserLang></NotepadPlus>",
    );
    assert_eq!(lang.lists[19], "a\r\nb");
    assert_eq!(lang.ext, "md\tx");
    // The writer normalises text to LF before the CRLF of text mode, and escapes the tab.
    let out = write(&UdlFile {
        kept: Vec::new(),
        langs: vec![lang],
    });
    assert!(out.contains(">a\r\nb</Keywords>"), "{out}");
    assert!(out.contains("ext=\"md&#09;x\""));
}

#[test]
fn encodings() {
    // UTF-16 with a BOM, as pugixml's guess_buffer_encoding reads it.
    let xml = lang_xml(r#"name="Ü""#, "");
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(one_bytes(&utf16).name, "Ü");
    let latin1 = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><NotepadPlus><UserLang name=\"\xDC\"><Settings/><KeywordLists/><Styles/></UserLang></NotepadPlus>";
    assert_eq!(one_bytes(latin1).name, "Ü");
}

#[test]
fn declared_latin1_udl_saves_consistent_utf8() {
    // Deviation from Notepad++, which keeps the ISO-8859-1 declaration over UTF-8 bytes.
    // The shipped light file (ASCII, so its bytes are also Latin-1), declared ISO-8859-1, with a
    // 0xDC (Latin-1 for U+00DC) in its name.
    let text = String::from_utf8_lossy(LIGHT)
        .replace("encoding=\"UTF-8\"", "encoding=\"ISO-8859-1\"")
        .replace("Markdown (preinstalled)", "Markdown (\u{1})");
    let latin1: Vec<u8> = text
        .bytes()
        .map(|b| if b == 1 { 0xDC } else { b })
        .collect();
    let file = read(&latin1, 0).expect("latin1");
    assert_eq!(file.langs[0].name, "Markdown (\u{dc})");
    let written = write(&file);
    assert!(written.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n"));
    assert!(written.contains("name=\"Markdown (\u{dc})\""));
    assert_eq!(read(written.as_bytes(), 0), Some(file));

    // A hand-built model gets the same declaration, and UTF-8 in any case is kept as written.
    let mut built = UdlFile::new();
    built.kept = vec![Kept::Declaration(vec![(
        "encoding".into(),
        "windows-1252".into(),
    )])];
    assert!(write(&built).starts_with("<?xml encoding=\"UTF-8\"?>"));
    built.kept = vec![Kept::Declaration(vec![("encoding".into(), "utf-8".into())])];
    assert!(write(&built).starts_with("<?xml encoding=\"utf-8\"?>"));
}

fn one_bytes(bytes: &[u8]) -> UserLang {
    read(bytes, 0).expect("readable").langs.remove(0)
}

#[test]
fn top_level_siblings_are_kept_in_place() {
    // pugixml accepts several top-level elements. Notepad++ takes the first NotepadPlus
    // (Parameters.cpp:2901), rebuilds only that one and appends it last (:4694-4700).
    let xml = "<?xml version=\"1.0\"?>\r\n<Extra a=\"1\">\r\n    <b>t &amp; u</b>\r\n</Extra>\r\n<!--c-->\r\n<NotepadPlus>\r\n    <UserLang name=\"L\"><Settings/><KeywordLists/><Styles/></UserLang>\r\n</NotepadPlus>\r\n<Tail/>\r\n";
    let file = read(xml.as_bytes(), 0).expect("several top-level elements read");
    assert_eq!(
        file.kept,
        vec![
            Kept::Declaration(vec![("version".into(), "1.0".into())]),
            Kept::Element("<Extra a=\"1\">\n    <b>t &amp; u</b>\n</Extra>".into()),
            Kept::Comment("c".into()),
            Kept::Element("<Tail/>".into()),
        ]
    );
    assert_eq!(file.langs[0].name, "L");
    let written = write(&file);
    assert!(written.starts_with(
        "<?xml version=\"1.0\"?>\r\n<Extra a=\"1\">\r\n    <b>t &amp; u</b>\r\n</Extra>\r\n<!--c-->\r\n<Tail/>\r\n<NotepadPlus>\r\n"
    ));
    // The language is not a write fixed point (UDL-WRITE-2); the kept nodes are.
    assert_eq!(
        read(written.as_bytes(), 0).expect("rewritten").kept,
        file.kept
    );

    // Text outside every element is dropped, as pugixml drops it (pugixml.cpp:3535).
    let file = read(b"x<NotepadPlus/>y", 0).expect("top-level text is ignored");
    assert_eq!(file.kept, Vec::new());
}

#[test]
fn shipped_light_udl_matches_independent_model() {
    // tools/gen_udl_expected.py derives this from the fixture with another XML parser and
    // upstream's name tables, not from this module.
    use super::expected_markdown::{EXT, LISTS, NAME, STYLES};
    let lang = &read(LIGHT, 0).expect("light").langs[0];
    assert_eq!((lang.name.as_str(), lang.ext.as_str()), (NAME, EXT));
    let lists: Vec<&str> = lang.lists.iter().map(String::as_str).collect();
    assert_eq!(lists, LISTS);
    let styles: Vec<_> = lang
        .styles
        .iter()
        .map(|s| {
            (
                s.id,
                s.fg,
                s.bg,
                s.color_style,
                s.font_name.as_str(),
                s.font_style,
                s.font_size,
                s.nesting,
            )
        })
        .collect();
    assert_eq!(styles, STYLES);
}

#[test]
fn declaration_by_save_path() {
    let lang = || one(&lang_xml(r#"name="L""#, ""));
    // Export and a new userDefineLang.xml start from createNewDeclaration (Parameters.cpp:4447,
    // :4628; NppXml.h:221-225): version 1.0, UTF-8, before the root.
    let exported = write(&UdlFile {
        langs: vec![lang()],
        ..UdlFile::new()
    });
    assert!(exported.starts_with(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<NotepadPlus>\r\n    <UserLang name=\"L\" ext=\"\" udlVersion=\"2.1\">\r\n"
    ));

    // A loaded file keeps the declaration it was loaded with (parse_declaration,
    // NppXml.h:101-105; saveFileUDL adds none, :107-125): none stays none.
    let bare = read(lang_xml(r#"name="L""#, "").as_bytes(), 0).expect("no declaration");
    assert_eq!(bare.kept, Vec::new());
    assert!(write(&bare).starts_with("<NotepadPlus>\r\n    <UserLang name=\"L\""));

    // A UTF-8 declaration is kept as loaded, every pseudo-attribute and its case.
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\" ?>{}",
        lang_xml(r#"name="L""#, "")
    );
    let loaded = read(xml.as_bytes(), 0).expect("utf-8 declaration");
    assert!(write(&loaded).starts_with(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\r\n<NotepadPlus>\r\n"
    ));

    // Only a loaded declaration naming another encoding is rewritten (UDL-WRITE-2).
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>{}",
        lang_xml(r#"name="L""#, "")
    );
    let loaded = read(xml.as_bytes(), 0).expect("utf-16 declaration over utf-8 bytes");
    assert!(write(&loaded).starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n"));
}
