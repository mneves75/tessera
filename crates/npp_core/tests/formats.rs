//! Ticket 2 of docs/specs/m4-languages/plan.md, format half: `langs.xml`, `stylers.xml`, the
//! themes and language detection (chapters 02-formats/langs.md and stylers.md). Expected values
//! come from Notepad++ v8.9.9's source and shipped files, never from running the code under test.

use std::collections::BTreeMap;
use std::path::Path;

use npp_core::formats::langs::{
    DETECT_BLOCK_BYTES, LangType, Langs, LangsFile, NB_LANG, TabSettings, keyword_class,
    lang_from_path, lang_from_text_beginning, lang_on_load, lang_on_rename, lang_on_save,
};
use npp_core::formats::stylers::{COLORSTYLE_ALL, Colour, STYLE_NOT_USED, Stylers, StylersFile};
use npp_core::formats::{FormatError, MAX_FILE_BYTES, is_in_list};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/npp");

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{FIXTURES}/{name}");
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn theme_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(format!("{FIXTURES}/themes"))
        .expect("themes/")
        .map(|entry| {
            let name = entry.expect("entry").file_name();
            format!("themes/{}", name.to_string_lossy())
        })
        .collect();
    names.sort();
    names
}

fn model_langs() -> Langs {
    LangsFile::parse(&fixture("langs.model.xml"))
        .expect("langs.model.xml")
        .langs
}

fn parse_langs(xml: &str) -> LangsFile {
    LangsFile::parse(xml.as_bytes()).expect("langs")
}

fn parse_stylers(xml: &str) -> StylersFile {
    StylersFile::parse(xml.as_bytes()).expect("stylers")
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("UTF-8")
}

#[test]
fn fixtures_match_sha256sums() {
    let list = std::fs::read_to_string(format!("{FIXTURES}/SHA256SUMS")).expect("SHA256SUMS");
    let expected: BTreeMap<String, String> = list
        .lines()
        .map(|line| {
            let (hash, name) = line.split_once("  ").expect("`<hash>  <name>` line");
            (name.to_owned(), hash.to_owned())
        })
        .collect();
    let mut names = vec!["langs.model.xml".to_owned(), "stylers.model.xml".to_owned()];
    names.extend(theme_names());
    let actual: BTreeMap<String, String> = names
        .into_iter()
        .map(|name| {
            let hash = hex(&sha256(&fixture(&name)));
            (name, hash)
        })
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(expected.len(), 24, "two model files and 22 themes");
    assert!(Path::new(FIXTURES).join(".gitattributes").exists());
}

// ---- langs.xml ----

/// LANG-01: every `<Language>` of the model names a `LangType` of `_langNameInfoArray`, and so a
/// lexer (`_lexerID`); only `normal` and `nfo` have none. Whether Lexilla creates each lexer is the lexilla
/// crate's test.
#[test]
fn lang_01_every_model_language_resolves() {
    let langs = model_langs();
    assert_eq!(langs.languages.len(), 96);
    for language in &langs.languages {
        assert_eq!(
            language.lang.lang_name(),
            language.name,
            "{} falls back to plain text",
            language.name
        );
        let no_lexer = language.lang.lexer_id() == "null";
        assert_eq!(
            no_lexer,
            ["normal", "nfo"].contains(&language.name.as_str())
        );
    }
    assert_eq!(LangType::ALL.len(), 97, "L_TEXT to L_STTXT");
    assert_eq!(
        LangType::from_lang_name("Python"),
        LangType::Text,
        "exact name"
    );
    assert_eq!(LangType::from_lang_name("go"), LangType::Golang);
    assert_eq!(LangType::Cpp.short_name(), "C++");
    assert_eq!(LangType::Javascript.lang_name(), "javascript.js");
    assert_eq!(LangType::Nim.lexer_id(), "nimrod");
}

#[test]
fn langs_reader_follows_feed_keywords_parameters() {
    let python = model_langs();
    let python = python.language("python").expect("python");
    assert_eq!(python.ext, "py pyw pyx pxd pxi pyi");
    assert_eq!(python.comment_line, "#");
    assert!(python.keywords[0].starts_with("False None True and as assert"));

    let file = parse_langs(
        r#"<NotepadPlus><Languages>
            <Language ext="nameless"/>
            <Language name="html" commentStart="&lt;!--" backspaceUnindent="yes">
                <Keywords name="instre1">a b</Keywords>
                <Keywords name="instre1">c</Keywords>
                <Keywords name="type7">t7</Keywords>
                <Keywords name="substyle8">s8</Keywords>
                <Keywords name="8">eight</Keywords>
                <Keywords name="9">nine</Keywords>
                <Keywords name="type2"></Keywords>
                <Keywords name="type3"><!--c-->x</Keywords>
                <Keywords>orphan</Keywords>
            </Language>
            <Language name="nosuch"/>
        </Languages></NotepadPlus>"#,
    );
    let langs = file.langs;
    assert_eq!(
        langs.languages.len(),
        2,
        "a <Language> without name is skipped"
    );
    let html = &langs.languages[0];
    assert_eq!(html.lang, LangType::Html);
    assert_eq!(html.comment_start, "<!--");
    assert_eq!(html.ext, "", "ext defaults to empty");
    assert!(html.backspace_unindent);
    assert_eq!(html.keywords[0], "c", "a later list of a class replaces it");
    assert_eq!(html.keywords[8], "eight", "\"8\" is slot 8, after type7's");
    assert_eq!(html.keywords[16], "s8");
    assert_eq!(html.keywords[3], "", "an empty list is not stored");
    assert_eq!(html.keywords[4], "c", "the first child is the comment");
    assert!(html.keywords.iter().all(|k| k != "nine" && k != "orphan"));
    assert_eq!(langs.languages[1].lang, LangType::Text, "unknown name");

    assert_eq!(keyword_class("instre2"), Some(1));
    assert_eq!(keyword_class("type1"), Some(2));
    assert_eq!(keyword_class("substyle1"), Some(9));
    assert_eq!(keyword_class("0"), Some(0));
    assert_eq!(keyword_class("9"), None);
    assert_eq!(keyword_class("Instre1"), None);
    assert_eq!(keyword_class("10"), None);
}

/// LANG-KW-3: 100 named languages at most.
#[test]
fn langs_reader_stops_at_nb_lang() {
    let mut xml = String::from("<NotepadPlus><Languages><Language/>");
    for i in 0..NB_LANG + 5 {
        xml.push_str(&format!("<Language name=\"l{i}\" ext=\"e{i}\"/>"));
    }
    xml.push_str("</Languages></NotepadPlus>");
    let langs = parse_langs(&xml).langs;
    assert_eq!(langs.languages.len(), NB_LANG);
    assert_eq!(langs.languages[NB_LANG - 1].name, "l99");
}

/// LANG-05: `tabSettings` through `Lang::setTabInfo` (`Parameters.h:997-1005`).
#[test]
fn lang_05_tab_settings() {
    let langs = model_langs();
    let four_spaces = Some(TabSettings {
        size: 4,
        replace_by_spaces: true,
    });
    assert_eq!(langs.language("python").expect("python").tab, four_spaces);
    assert_eq!(langs.language("yaml").expect("yaml").tab, four_spaces);
    let with_tab: Vec<&str> = langs
        .languages
        .iter()
        .filter(|l| l.tab.is_some())
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(with_tab, ["python", "yaml"]);

    assert_eq!(TabSettings::from_info(132), four_spaces);
    assert_eq!(TabSettings::from_info(-1), None);
    assert_eq!(TabSettings::from_info(128), None, "size bits 0");
    assert_eq!(
        TabSettings::from_info(3),
        Some(TabSettings {
            size: 3,
            replace_by_spaces: false
        })
    );
    assert_eq!(TabSettings::info(four_spaces), 132);
    assert_eq!(TabSettings::info(None), -1);

    let file = parse_langs(
        r#"<NotepadPlus><Languages>
            <Language name="a" tabSettings="132"/><Language name="b" tabSettings="-1"/>
            <Language name="c" tabSettings="128"/><Language name="d" tabSettings=""/>
            <Language name="e"/></Languages></NotepadPlus>"#,
    );
    let tabs: Vec<_> = file.langs.languages.iter().map(|l| l.tab).collect();
    assert_eq!(tabs, [four_spaces, None, None, None, None]);
}

// ---- detection ----

/// LANG-02: `getLangFromExt` and `isInList`.
#[test]
fn lang_02_extension_lookup() {
    let langs = model_langs();
    let find = |path: &str| lang_from_path(path, &langs, None);
    assert_eq!(find("a.py"), LangType::Python);
    assert_eq!(find("a.PY"), LangType::Python, "case is ignored");
    assert_eq!(find("/x/y/main.cpp"), LangType::Cpp);
    assert_eq!(find("C:\\src\\Main.Java"), LangType::Java);
    assert_eq!(find("a.go"), LangType::Golang);
    // `tex` is in both `latex` (earlier) and `tex` (later): the scan runs from the last language.
    assert_eq!(find("paper.tex"), LangType::Tex);
    assert_eq!(find("a.unknownext"), LangType::Text);
    assert_eq!(find("a."), LangType::Text);
    assert_eq!(find("noext"), LangType::Text);

    // A duplicated extension in a user file: the later language wins.
    let file = parse_langs(
        r#"<NotepadPlus><Languages><Language name="c" ext="dup"/>
           <Language name="cpp" ext="dup"/><Language name="java" ext=""/></Languages></NotepadPlus>"#,
    );
    assert_eq!(lang_from_path("x.dup", &file.langs, None), LangType::Cpp);

    // Words of 63 and 64 UTF-16 units.
    let w63 = "a".repeat(63);
    let w64 = "b".repeat(64);
    assert!(is_in_list(&w63, &format!("x {w63}")));
    assert!(!is_in_list(&w64, &w64));
    assert!(
        !is_in_list("x", &format!("{w64} x")),
        "a long word stops the search"
    );
    assert!(
        is_in_list("x", &format!("x {w64}")),
        "words before it still match"
    );
    let wide = "é".repeat(63);
    assert!(is_in_list(&wide, &wide), "63 units, 126 bytes");
    assert!(
        is_in_list("py", "  c   py "),
        "runs of spaces separate words"
    );
    assert!(!is_in_list("p", "py"));
    assert!(!is_in_list("É", "é"), "only A-Z fold");
    assert!(!is_in_list("", "a b"));
}

/// LANG-EXT-2 step 1: a lexer's user extensions win over every `langs.xml` list, scanned in the
/// styles' sorted order, and a lexer whose name is no language answers plain text at once.
#[test]
fn user_extensions_win() {
    let langs = model_langs();
    let styles = parse_stylers(
        r#"<NotepadPlus><LexerStyles>
             <LexerType name="python" desc="Python" ext="py txt"/>
             <LexerType name="ruby" desc="Ruby" ext="mine"/>
             <LexerType name="perl" desc="Perl" ext="MINE"/>
             <LexerType name="nosuch" desc="Aaa" ext="c"/>
           </LexerStyles><GlobalStyles/></NotepadPlus>"#,
    )
    .stylers;
    let find = |path: &str| lang_from_path(path, &langs, Some(&styles));
    assert_eq!(find("a.txt"), LangType::Python);
    assert_eq!(find("a.mine"), LangType::Perl, "Perl sorts before Ruby");
    assert_eq!(
        find("a.c"),
        LangType::Text,
        "no scan of langs.xml after a hit"
    );
    assert_eq!(find("a.cpp"), LangType::Cpp);
}

/// LANG-EXT-1 and LANG-NAME-1.
#[test]
fn lang_03_file_names_and_extension_edges() {
    let langs = model_langs();
    let find = |path: &str| lang_from_path(path, &langs, None);
    for (name, lang) in [
        ("MAKEFILE", LangType::Makefile),
        ("/p/gnuMakefile", LangType::Makefile),
        ("CMAKELISTS.TXT", LangType::Cmake),
        ("sconstruct", LangType::Python),
        ("SConscript", LangType::Python),
        ("WScript", LangType::Python),
        ("rakefile", LangType::Ruby),
        ("VAGRANTFILE", LangType::Ruby),
        ("Crontab", LangType::Bash),
        ("pkgbuild", LangType::Bash),
        ("APKBuild", LangType::Bash),
    ] {
        assert_eq!(find(name), lang, "{name}");
    }
    assert_eq!(
        find("Makefile.bak"),
        LangType::Text,
        "the whole name must match"
    );
    assert_eq!(find("dir/makefile/x"), LangType::Text);
    // PathFindExtension: a space or separator anywhere after the last dot discards it.
    assert_eq!(find("my file.py"), LangType::Python);
    assert_eq!(find("a.py b"), LangType::Text);
    assert_eq!(find("v1.py/run"), LangType::Text);
    assert_eq!(find("v1.py\\run"), LangType::Text);
    assert_eq!(find(".py"), LangType::Python);
}

/// LANG-04: the first-line table at position 0 and position 1, and the shebangs.
#[test]
fn lang_04_first_line() {
    for (pattern, lang) in [
        ("<?xml", LangType::Xml),
        ("<?php", LangType::Php),
        ("<html", LangType::Html),
        ("<!DOCTYPE html", LangType::Html),
        ("<?", LangType::Php),
    ] {
        let at_0 = format!("{pattern} rest\n");
        let at_1 = format!("x{pattern} rest\n");
        assert_eq!(lang_from_text_beginning(at_0.as_bytes()), lang, "{pattern}");
        assert_eq!(
            lang_from_text_beginning(at_1.as_bytes()),
            LangType::Text,
            "x{pattern}"
        );
    }
    let detect = |s: &[u8]| lang_from_text_beginning(s);
    assert_eq!(detect(b"<?xml"), LangType::Xml);
    assert_eq!(detect(b"<?x"), LangType::Text, "3 bytes or fewer");
    assert_eq!(
        detect(b" \t\r\n  <?xml version"),
        LangType::Xml,
        "leading blanks skipped"
    );
    assert_eq!(
        detect(b"\xEF\xBB\xBF<html>"),
        LangType::Html,
        "UTF-8 BOM skipped"
    );
    assert_eq!(
        detect(b"\xFF\xFE\x00<?xml"),
        LangType::Xml,
        "upstream's UTF-16 LE test"
    );
    assert_eq!(
        detect(b"\xFF\xFE<\x00?\x00"),
        LangType::Text,
        "a real UTF-16 BOM is not"
    );
    assert_eq!(detect(b"<HTML>"), LangType::Text, "case counts");
    assert_eq!(
        detect(b"<?ph\np"),
        LangType::Php,
        "\"<?\" after <?php and <?xml"
    );
    assert_eq!(detect(b"    \n\n\t"), LangType::Text);

    assert_eq!(detect(b"#!/bin/sh\n"), LangType::Bash);
    assert_eq!(detect(b"#!/usr/bin/env python3\n"), LangType::Python);
    assert_eq!(detect(b"#!/usr/bin/perl -w"), LangType::Perl);
    assert_eq!(detect(b"#!/usr/bin/php"), LangType::Php);
    assert_eq!(detect(b"#!/usr/bin/env ruby"), LangType::Ruby);
    assert_eq!(detect(b"#!/usr/bin/env node"), LangType::Javascript);
    assert_eq!(
        detect(b"#!/usr/bin/tclkit"),
        LangType::Text,
        "unknown interpreter"
    );
    assert_eq!(
        detect(b"#!/usr/bin/fish"),
        LangType::Bash,
        "\"sh\" inside fish"
    );
    assert_eq!(
        detect(b"#!/usr/bin/bash"),
        LangType::Bash,
        "\"sh\" inside bash"
    );
    assert_eq!(
        detect(b"#!/opt/shell/python"),
        LangType::Bash,
        "sh is tested first"
    );
    assert_eq!(
        detect(b" #!/bin/sh"),
        LangType::Bash,
        "after skipped blanks"
    );
    assert_eq!(detect(b"x#!/bin/sh"), LangType::Text);
    // Only the first 40 bytes, cut at the first CR or LF.
    let long = format!("#!/{}/python", "d".repeat(40));
    assert_eq!(detect(long.as_bytes()), LangType::Text);
    assert_eq!(detect(b"#!/usr/bin/env\npython"), LangType::Text);
    assert_eq!(detect(b"#!/usr/bin/env\rpython"), LangType::Text);
}

#[test]
fn detection_follows_langs_xml() {
    let langs = model_langs();
    let model = StylersFile::parse(&fixture("stylers.model.xml"))
        .expect("stylers.model.xml")
        .stylers;
    let styles = Some(&model);

    // The path decides first; content only refines plain text.
    assert_eq!(
        lang_on_load("a.py", b"<?xml version", &langs, styles),
        LangType::Python
    );
    assert_eq!(
        lang_on_load("a.txt", b"<?xml version", &langs, styles),
        LangType::Xml
    );
    assert_eq!(
        lang_on_load("README", b"#!/bin/sh\n", &langs, styles),
        LangType::Bash
    );

    // On load the signature is found inside the first block only.
    let mut inside = vec![b' '; DETECT_BLOCK_BYTES - 5];
    inside.extend_from_slice(b"<?xml and more");
    assert_eq!(
        lang_on_load("a.txt", &inside, &langs, styles),
        LangType::Xml
    );
    let mut outside = vec![b' '; DETECT_BLOCK_BYTES];
    outside.extend_from_slice(b"<?xml and more");
    assert_eq!(
        lang_on_load("a.txt", &outside, &langs, styles),
        LangType::Text
    );
    // On save the whole document counts.
    assert_eq!(lang_on_save(LangType::Text, &outside), LangType::Xml);
    assert_eq!(lang_on_save(LangType::Cpp, b"<?xml "), LangType::Cpp);

    // LANG-USER-1: a language picked from the menu survives a rename; another is decided again.
    assert_eq!(
        lang_on_rename(LangType::Sql, true, "b.py", &langs, styles),
        LangType::Sql
    );
    assert_eq!(
        lang_on_rename(LangType::Sql, false, "b.py", &langs, styles),
        LangType::Python
    );
    assert_eq!(
        lang_on_rename(LangType::Sql, false, "b.unknown", &langs, styles),
        LangType::Text
    );
    // The model's lexers claim no extension.
    assert!(model.lexers.iter().all(|l| l.user_ext.is_empty()));
}

// ---- stylers.xml and themes ----

#[test]
fn stylers_model_reads_as_shipped() {
    let model = StylersFile::parse(&fixture("stylers.model.xml"))
        .expect("stylers.model.xml")
        .stylers;
    assert_eq!(model.lexers.len(), 93);
    assert_eq!(model.widgets.len(), 53);
    let sorted: Vec<&str> = model.sorted_lexers().map(|l| l.desc.as_str()).collect();
    assert_eq!(sorted.last(), Some(&"Search result"));
    assert_eq!(
        model.lexers[0].name, "actionscript",
        "the model keeps file order"
    );
    let descs: Vec<&str> = sorted[..92].to_vec();
    let mut sorted = descs.clone();
    sorted.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    assert_eq!(descs, sorted);

    let actionscript = model.lexer("actionscript").expect("actionscript");
    assert_eq!(actionscript.desc, "ActionScript");
    let instruction = actionscript.style("INSTRUCTION WORD").expect("style");
    assert_eq!(instruction.id, 5);
    assert_eq!(instruction.fg.rgb(), Some([0x00, 0x00, 0xFF]));
    assert_eq!(instruction.bg.rgb(), Some([0xFF, 0xFF, 0xFF]));
    assert_eq!(instruction.font_style, 1);
    assert_eq!(instruction.font_size, 0, "fontSize=\"\" is 0");
    assert_eq!(instruction.font_name.as_deref(), Some(""));
    assert_eq!(instruction.keyword_class, Some(0));
    assert_eq!(instruction.colour_style, COLORSTYLE_ALL);

    let default = model.widget("Default Style").expect("Default Style");
    assert_eq!(default.id, 32);
    assert_eq!(default.font_name.as_deref(), Some("Courier New"));
    assert_eq!(default.font_size, 10);
    let caret_line = model
        .widget("Current line background colour")
        .expect("widget");
    assert_eq!(caret_line.bg.rgb(), Some([0xE8, 0xE8, 0xFF]));
    assert_eq!(caret_line.fg, Colour::NOT_SET);
    assert_eq!(caret_line.font_style, STYLE_NOT_USED);

    let dark = StylersFile::parse(&fixture("themes/DarkModeDefault.xml"))
        .expect("DarkModeDefault.xml")
        .stylers;
    assert_eq!(dark.lexers.len(), 93);
}

/// STYLE-READ-1, STYLE-READ-2, STYLE-READ-3.
#[test]
fn stylers_reader_follows_feed_styler_array() {
    let file = parse_stylers(
        r#"<NotepadPlus><LexerStyles>
             <LexerType desc="nameless"><WordsStyle name="X" styleID="1"/></LexerType>
             <LexerType name="cpp" desc="C++">
               <WordsStyle name="NOID" fgColor="123456"/>
               <WordsStyle name="EMPTYID" styleID=""/>
               <WordsStyle name="A" styleID="5" fgColor="FF8000" colorStyle="1" nesting="3"
                   fontStyle="6" fontSize="12" keywordClass="type1">own words</WordsStyle>
               <WordsStyle name="A" styleID="6"/>
             </LexerType>
           </LexerStyles><GlobalStyles>
             <WidgetStyle name="W" styleID="0" bgColor="GGGGGG"/>
             <WidgetStyle name="W" styleID="9"/>
             <WidgetStyle name="NOID"/>
             <WidgetStyle styleID="2"/>
             <WidgetStyle styleID="3"/>
           </GlobalStyles></NotepadPlus>"#,
    )
    .stylers;
    assert_eq!(stylers_names(&file), ["cpp"]);
    let cpp = &file.lexers[0];
    let ids: Vec<i32> = cpp.styles.iter().map(|s| s.id).collect();
    assert_eq!(ids, [0, 5, 6], "no styleID skipped; an empty one is 0");
    let a = &cpp.styles[1];
    assert_eq!(a.fg.rgb(), Some([0xFF, 0x80, 0x00]));
    assert_eq!(a.bg, Colour::NOT_SET);
    assert_eq!(a.colour_style, 1);
    assert_eq!(a.nesting, 3);
    assert_eq!(a.font_style, 6);
    assert_eq!(a.font_size, 12);
    assert_eq!(a.font_name, None);
    assert_eq!(a.keyword_class, Some(2));
    assert_eq!(a.keywords, "own words");
    assert_eq!(cpp.user_ext, "");

    let widgets: Vec<(i32, &str)> = file
        .widgets
        .iter()
        .map(|w| (w.id, w.name.as_str()))
        .collect();
    // The second "W" is skipped by name; nameless ones are never duplicates.
    assert_eq!(widgets, [(0, "W"), (2, ""), (3, "")]);
    assert_eq!(
        file.widgets[0].bg,
        Colour::NOT_SET,
        "bad colour: not set, no error"
    );

    // Without <LexerStyles> nothing is read; without <GlobalStyles> the lexers stay.
    let none = parse_stylers(
        "<NotepadPlus><GlobalStyles><WidgetStyle name=\"W\" styleID=\"0\"/></GlobalStyles></NotepadPlus>",
    );
    assert_eq!(none.stylers, Stylers::default());
    let lexers_only = parse_stylers(
        "<NotepadPlus><LexerStyles><LexerType name=\"c\"/></LexerStyles></NotepadPlus>",
    );
    assert_eq!(lexers_only.stylers.lexers.len(), 1);
    assert!(lexers_only.stylers.widgets.is_empty());
}

fn stylers_names(stylers: &Stylers) -> Vec<&str> {
    stylers.lexers.iter().map(|l| l.name.as_str()).collect()
}

/// `writeStyles` and `writeStyle2Element` on an unchanged model, worked by hand from
/// `Parameters.cpp:8983-9044` and pugixml's `node_output`.
#[test]
fn stylers_writer_follows_write_style2element() {
    let input = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n",
        "<!--\n  theme credits\n-->\n",
        "<NotepadPlus modelDate=\"1\" extra=\"kept\">\n",
        "  <LexerStyles>\n",
        "    <LexerType name=\"c\" desc=\"C\">\n",
        "      <WordsStyle name=\"A\" styleID=\"1\" fgColor=\"ff8000\" bgColor=\"GGGGGG\" colorStyle=\"3\" fontName=\"\" fontSize=\"\" />\n",
        "      <WordsStyle name=\"B\" styleID=\"2\" fgColor=\"FFF\" colorStyle=\"1\" fontStyle=\"2\">kw</WordsStyle>\n",
        "      <WordsStyle name=\"B\" styleID=\"3\" fgColor=\"00FF00\" />\n",
        "      <WordsStyle name=\"C\" fgColor=\"abc\" />\n",
        "      <Unknown a=\"1\"/>\n",
        "    </LexerType>\n",
        "    <LexerType desc=\"nameless\" />\n",
        "  </LexerStyles>\n",
        "  <GlobalStyles>\n",
        "    <WidgetStyle name=\"W\" styleID=\"0\" fgColor=\"000000\" fontSize=\"10\" />\n",
        "    <WidgetStyle name=\"W\" styleID=\"5\" fgColor=\"FFFFFF\" />\n",
        "  </GlobalStyles>\n",
        "</NotepadPlus>\n",
    );
    let expected = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n",
        "<!--\r\n  theme credits\r\n-->\r\n",
        "<NotepadPlus modelDate=\"1\" extra=\"kept\">\r\n",
        "    <LexerStyles>\r\n",
        "        <LexerType name=\"c\" desc=\"C\" ext=\"\">\r\n",
        "            <WordsStyle name=\"A\" styleID=\"1\" fgColor=\"FF8000\" bgColor=\"GGGGGG\" fontName=\"\" fontSize=\"\" />\r\n",
        "            <WordsStyle name=\"B\" styleID=\"2\" fgColor=\"000FFF\" colorStyle=\"1\" fontStyle=\"2\">kw</WordsStyle>\r\n",
        "            <WordsStyle name=\"B\" styleID=\"3\" fgColor=\"00FF00\" />\r\n",
        "            <WordsStyle name=\"C\" fgColor=\"abc\" />\r\n",
        "            <Unknown a=\"1\" />\r\n",
        "        </LexerType>\r\n",
        "        <LexerType desc=\"nameless\" />\r\n",
        "    </LexerStyles>\r\n",
        "    <GlobalStyles>\r\n",
        "        <WidgetStyle name=\"W\" styleID=\"0\" fgColor=\"000000\" fontSize=\"10\" />\r\n",
        "        <WidgetStyle name=\"W\" styleID=\"5\" fgColor=\"000000\" fontSize=\"10\" />\r\n",
        "    </GlobalStyles>\r\n",
        "</NotepadPlus>\r\n",
    );
    let file = parse_stylers(input);
    let written = text(file.to_bytes());
    assert_eq!(written, expected);
    assert_eq!(
        parse_stylers(&written).stylers,
        file.stylers,
        "model equality"
    );
    assert_eq!(
        text(parse_stylers(&written).to_bytes()),
        written,
        "fixed point"
    );
}

/// STYLE-WRITE-3: each lexer of a duplicated name writes back to its own element, whatever the
/// `desc` sort puts first.
#[test]
fn duplicate_lexers_keep_their_own_element() {
    let input = concat!(
        "<NotepadPlus><LexerStyles>",
        "<LexerType name=\"cpp\" desc=\"Z\" ext=\"z\"><WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"FF0000\"/></LexerType>",
        "<LexerType name=\"cpp\" desc=\"A\" ext=\"a\"><WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"0000FF\"/></LexerType>",
        "</LexerStyles></NotepadPlus>",
    );
    let file = parse_stylers(input);
    let written = text(file.to_bytes());
    let z = written.find("desc=\"Z\" ext=\"z\"").expect("Z keeps z");
    let a = written.find("desc=\"A\" ext=\"a\"").expect("A keeps a");
    assert!(z < a, "file order kept");
    assert_eq!(written[z..a].matches("FF0000").count(), 1, "Z keeps red");
    assert_eq!(written[a..].matches("0000FF").count(), 1, "A keeps blue");
    assert_eq!(parse_stylers(&written).stylers, file.stylers);
    // Detection still scans in the sorted order: A before Z.
    let descs: Vec<&str> = file
        .stylers
        .sorted_lexers()
        .map(|l| l.desc.as_str())
        .collect();
    assert_eq!(descs, ["A", "Z"]);
}

#[test]
fn stylers_writer_writes_model_changes() {
    let mut file = StylersFile::parse(&fixture("stylers.model.xml")).expect("model");
    let lexer = file
        .stylers
        .lexers
        .iter_mut()
        .find(|l| l.name == "python")
        .expect("python");
    lexer.user_ext = "pyw2 sage".into();
    let style = &mut lexer.styles[0];
    style.fg = Colour::from_attribute("123456");
    style.font_style = 3;
    style.font_size = 14;
    style.font_name = Some("Menlo".into());
    style.keywords = "mine".into();
    let changed = file.stylers.clone();
    let reread = StylersFile::parse(&file.to_bytes())
        .expect("written")
        .stylers;
    let python = reread.lexer("python").expect("python");
    assert_eq!(python.user_ext, "pyw2 sage");
    assert_eq!(python.styles[0].fg.rgb(), Some([0x12, 0x34, 0x56]));
    assert_eq!(python.styles[0].keywords, "mine");
    // The font name is written only over a different, existing name: "" is replaced.
    assert_eq!(python.styles[0].font_name.as_deref(), Some("Menlo"));
    assert_eq!(reread, changed);
    assert_eq!(
        lang_from_path("x.sage", &model_langs(), Some(&reread)),
        LangType::Python
    );
}

/// The model of every shipped file survives parse, write, parse; the written bytes are a fixed
/// point of the writer. The first write is not the input: Notepad++'s own save would reformat
/// these hand-made files the same way (declaration, indents, `ext=""`, CR LF).
fn assert_round_trip(name: &str) -> (Vec<u8>, Vec<u8>) {
    let input = fixture(name);
    let file = StylersFile::parse(&input).unwrap_or_else(|e| panic!("{name}: {e}"));
    let written = file.to_bytes();
    let again = StylersFile::parse(&written).unwrap_or_else(|e| panic!("{name} written: {e}"));
    assert_eq!(again.stylers, file.stylers, "{name}: model equality");
    assert_eq!(again.to_bytes(), written, "{name}: fixed point");
    (input, written)
}

#[test]
fn every_shipped_theme_round_trips() {
    let names = theme_names();
    assert_eq!(names.len(), 22);
    for name in names {
        let (input, written) = assert_round_trip(&name);
        let input = String::from_utf8(input).expect("UTF-8");
        assert!(text(written).starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n"));
        assert!(input.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>"));
    }
}

#[test]
fn stylers_model_round_trips() {
    let (input, written) = assert_round_trip("stylers.model.xml");
    // stylers.model.xml is close to pugixml's layout, CR LF included. Its unchanged model writes
    // the input with exactly these rewrites:
    let input = String::from_utf8(input).expect("UTF-8");
    // the declaration has no space before `?>` (`node_output_simple`, `pugixml.cpp:4330-4334`);
    let mut expected = input.replacen("\"UTF-8\" ?>", "\"UTF-8\"?>", 1);
    // an empty element ends ` />` (`node_output_start`, `:4226-4286`);
    expected = expected.replace("\"/>", "\" />");
    // attributes are separated by one space (`node_output_attributes`, `:4205-4208`);
    expected = single_spaced_attributes(&expected);
    // colours are six upper-case digits (`writeStyle2Element`, `Parameters.cpp:8989`);
    expected = upper_case_colours(&expected);
    // `>` and `'` are not escaped in attributes (`text_output_escaped`, `pugixml.cpp:4018`); the
    // file has no `&gt;` or `&apos;` in character data;
    assert_eq!(input.matches("&gt;").count(), 1);
    assert_eq!(input.matches("&apos;").count(), 1);
    expected = expected.replace("&gt;", ">").replace("&apos;", "'");
    // and every line is indented four spaces a level (`text_output_indent`, `:4105`).
    expected = expected.replace(
        "\r\n       <LexerType name=\"verilog\"",
        "\r\n        <LexerType name=\"verilog\"",
    );
    assert_eq!(text(written), expected);
}

/// `"  name=` becomes `" name=`: runs of spaces after a closing quote.
fn single_spaced_attributes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '"' && previous != '=' && chars.peek() == Some(&' ') {
            while chars.peek() == Some(&' ') {
                chars.next();
            }
            out.push(' ');
        }
        previous = c;
    }
    out
}

fn upper_case_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("Color=\"") {
        let (head, tail) = rest.split_at(at + "Color=\"".len());
        out.push_str(head);
        let digits = tail.get(..6).unwrap_or("");
        if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.push_str(&digits.to_ascii_uppercase());
            rest = &tail[6..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

#[test]
fn langs_model_round_trips() {
    let input = fixture("langs.model.xml");
    let file = LangsFile::parse(&input).expect("langs.model.xml");
    let written = file.to_bytes();
    let again = LangsFile::parse(&written).expect("written");
    assert_eq!(again.langs, file.langs, "model equality");
    assert_eq!(again.to_bytes(), written, "fixed point");
    let written = text(written);
    assert!(written.starts_with(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n",
        "<NotepadPlus modelDate=\"20261005\">\r\n",
        "    <!-- The keywords of the supported languages, don't touch them! -->\r\n",
    )));
    assert!(written.contains("\r\n        <Language name=\"normal\" ext=\"txt\" />\r\n"));
    assert!(written.contains("<Keywords name=\"substyle1\" />"));
    assert!(written.contains(" commentStart=\"&lt;!--\" commentEnd=\"-->\">"));
    assert!(
        !written.contains("tabSettings=\"-1\""),
        "no language was changed"
    );
}

/// `insertTabInfo` (`Parameters.cpp:8943-8981`): both attributes, set or appended.
#[test]
fn langs_writer_writes_tab_changes() {
    let mut file = parse_langs(
        "<NotepadPlus><Languages><Language name=\"c\" ext=\"c\"/><Language name=\"python\" tabSettings=\"132\"/></Languages></NotepadPlus>",
    );
    file.langs.languages[0].tab = Some(TabSettings {
        size: 2,
        replace_by_spaces: true,
    });
    file.langs.languages[1].tab = None;
    file.langs.languages[1].backspace_unindent = true;
    let written = text(file.to_bytes());
    assert_eq!(
        written,
        concat!(
            // `xml_document::save` adds a declaration when there is none (`pugixml.cpp:7921-7926`).
            "<?xml version=\"1.0\"?>\r\n<NotepadPlus>\r\n    <Languages>\r\n",
            "        <Language name=\"c\" ext=\"c\" tabSettings=\"130\" backspaceUnindent=\"no\" />\r\n",
            "        <Language name=\"python\" tabSettings=\"-1\" backspaceUnindent=\"yes\" />\r\n",
            "    </Languages>\r\n</NotepadPlus>\r\n",
        )
    );
    assert_eq!(parse_langs(&written).langs, file.langs);
}

/// `parse_eol` and `parse_wconv_attribute` (`NppXml.h:39-41`): CR LF and CR in text become LF, in
/// an attribute a space; a UTF-8 byte order mark is skipped and not written back
/// (`xml_document::save`, `pugixml.cpp:7910`). Saving twice adds nothing.
#[test]
fn line_ends_and_bom_round_trip() {
    let input = concat!(
        "\u{FEFF}<NotepadPlus><Languages>",
        "<Language name=\"c\" ext=\"a\r\nb\rc\td\">",
        "<Keywords name=\"instre1\">x\r\ny\rz</Keywords>",
        "</Language></Languages></NotepadPlus>",
    );
    let file = parse_langs(input);
    let c = &file.langs.languages[0];
    assert_eq!(c.keywords[0], "x\ny\nz");
    assert_eq!(c.ext, "a b c d");
    let once = text(file.to_bytes());
    assert!(!once.starts_with('\u{FEFF}'));
    assert!(once.contains("<Keywords name=\"instre1\">x\r\ny\r\nz</Keywords>"));
    let again = parse_langs(&once);
    assert_eq!(again.langs, file.langs);
    assert_eq!(text(again.to_bytes()), once, "fixed point");
}

/// CDATA is a child of its own (`pugixml.cpp:3172-3190`), kept even when blank, and only the
/// first child supplies keywords (`Parameters.cpp:6018-6027`, styles `:5524-5527`).
#[test]
fn cdata_is_its_own_child() {
    let file = parse_langs(concat!(
        "<NotepadPlus><Languages><Language name=\"c\">",
        "<Keywords name=\"instre1\">foo<![CDATA[bar]]></Keywords>",
        "<Keywords name=\"instre2\"><![CDATA[a<b\r\nc]]>tail</Keywords>",
        "</Language></Languages></NotepadPlus>",
    ));
    let c = &file.langs.languages[0];
    assert_eq!(c.keywords[0], "foo");
    assert_eq!(
        c.keywords[1], "a<b\nc",
        "CDATA is not unescaped; its CR LF is LF"
    );
    let written = text(file.to_bytes());
    assert!(written.contains("<Keywords name=\"instre1\">foo<![CDATA[bar]]></Keywords>"));
    assert!(written.contains("<Keywords name=\"instre2\"><![CDATA[a<b\r\nc]]>tail</Keywords>"));
    assert_eq!(parse_langs(&written).langs, file.langs);

    let styles = parse_stylers(concat!(
        "<NotepadPlus><LexerStyles><LexerType name=\"c\">",
        "<WordsStyle name=\"A\" styleID=\"1\"><![CDATA[ ]]></WordsStyle>",
        "<WordsStyle name=\"B\" styleID=\"2\">x<![CDATA[y]]></WordsStyle>",
        "</LexerType></LexerStyles></NotepadPlus>",
    ));
    let lexer = &styles.stylers.lexers[0];
    assert_eq!(lexer.styles[0].keywords, " ", "blank CDATA is kept");
    assert_eq!(lexer.styles[1].keywords, "x");
    let written = text(styles.to_bytes());
    // writeStyle2Element sets the last child's value: the CDATA of B takes B's keywords.
    assert!(written.contains("styleID=\"1\"><![CDATA[ ]]></WordsStyle>"));
    assert!(written.contains("styleID=\"2\">x<![CDATA[x]]></WordsStyle>"));
}

// ---- blank, malformed, huge ----

#[test]
fn blank_and_malformed_inputs_are_typed_errors() {
    let model = fixture("stylers.model.xml");
    let truncated = &model[..model.len() / 2];
    let cases: [(&str, &[u8]); 6] = [
        ("blank", b""),
        ("blanks", b"  \r\n "),
        ("truncated", truncated),
        ("not XML", b"fgColor=FF0000"),
        ("two roots", b"<NotepadPlus/><NotepadPlus/>"),
        (
            "DTD",
            b"<!DOCTYPE x [<!ENTITY e \"v\">]><NotepadPlus>&e;</NotepadPlus>",
        ),
    ];
    for (what, bytes) in cases {
        assert!(
            matches!(StylersFile::parse(bytes), Err(FormatError::Xml(_))),
            "{what}"
        );
        assert!(
            matches!(LangsFile::parse(bytes), Err(FormatError::Xml(_))),
            "{what}"
        );
    }
    assert_eq!(
        StylersFile::parse(b"<?xml version=\"1.0\"?><Languages/>").err(),
        Some(FormatError::WrongRoot)
    );
    assert_eq!(
        LangsFile::parse(b"<notepadplus/>").err(),
        Some(FormatError::WrongRoot)
    );
    assert_eq!(
        LangsFile::parse(b"<NotepadPlus>\xFF</NotepadPlus>").err(),
        Some(FormatError::NotUtf8)
    );
    // A root without <Languages> reads as no languages.
    assert!(parse_langs("<NotepadPlus/>").langs.languages.is_empty());
    // A colour that is not hexadecimal is a bounded result, never an error.
    let bad = parse_stylers(
        "<NotepadPlus><LexerStyles><LexerType name=\"c\"><WordsStyle name=\"A\" styleID=\"1\" fgColor=\"GGGGGG\" bgColor=\"FFF\"/></LexerType></LexerStyles></NotepadPlus>",
    );
    let style = &bad.stylers.lexers[0].styles[0];
    assert_eq!(style.fg, Colour::NOT_SET);
    assert_eq!(style.bg.rgb(), Some([0x00, 0x0F, 0xFF]));
}

#[test]
fn huge_inputs_are_bounded() {
    // A 50 MB keyword list passes through unchanged.
    let words = "w ".repeat(25 << 20);
    let xml = format!(
        "<NotepadPlus><Languages><Language name=\"c\"><Keywords name=\"instre1\">{words}</Keywords></Language></Languages></NotepadPlus>"
    );
    let file = parse_langs(&xml);
    assert_eq!(file.langs.languages[0].keywords[0], words);
    assert_eq!(parse_langs(&text(file.to_bytes())).langs, file.langs);

    // 50 MB of empty elements exceeds the node limit.
    let many = format!(
        "<NotepadPlus>{}</NotepadPlus>",
        "<a/>".repeat(50 << 20 >> 2)
    );
    assert_eq!(
        StylersFile::parse(many.as_bytes()).err(),
        Some(FormatError::TooManyNodes)
    );
    // CDATA sections roxmltree merges into one text node still become a node each
    // (`parse.rs:599-640`), so they count too.
    let sections = format!(
        "<NotepadPlus>{}</NotepadPlus>",
        "<![CDATA[]]>".repeat(1_000_001)
    );
    assert_eq!(
        StylersFile::parse(sections.as_bytes()).err(),
        Some(FormatError::TooManyNodes)
    );

    // Past the size bound the file is not parsed at all.
    let oversized = vec![b' '; MAX_FILE_BYTES + 1];
    assert_eq!(
        LangsFile::parse(&oversized).err(),
        Some(FormatError::TooLarge(MAX_FILE_BYTES + 1))
    );

    // Deep nesting is refused before the parser recurses; the bound itself still reads,
    // writes and reads back.
    let nest = |depth: usize| {
        format!(
            "<NotepadPlus><LexerStyles>{}<!-- <a> -->{}</LexerStyles></NotepadPlus>",
            "<x q='>'>".repeat(depth),
            "</x>".repeat(depth)
        )
    };
    assert_eq!(
        StylersFile::parse(nest(200_000).as_bytes()).err(),
        Some(FormatError::TooDeep)
    );
    assert_eq!(
        StylersFile::parse(nest(63).as_bytes()).err(),
        Some(FormatError::TooDeep),
        "63 <x> inside two levels"
    );
    let file = parse_stylers(&nest(62));
    assert!(file.stylers.lexers.is_empty());
    let written = text(file.to_bytes());
    assert_eq!(parse_stylers(&written).stylers, file.stylers);
    // Self-closing and closed siblings do not add depth.
    let wide = format!(
        "<NotepadPlus><LexerStyles>{}</LexerStyles></NotepadPlus>",
        "<x/><y></y>".repeat(100_000)
    );
    assert!(StylersFile::parse(wide.as_bytes()).is_ok());
}

/// 100,000 styles of one name, and 100,000 widgets of distinct names, read and save in linear
/// time: a quadratic lookup is about 5e9 comparisons and blows the bound by minutes.
#[test]
fn many_same_named_styles_save_in_linear_time() {
    let count = 100_000;
    let styles = "<WordsStyle name=\"S\" styleID=\"1\" fgColor=\"112233\"/>".repeat(count);
    let widgets: String = (0..count)
        .map(|i| format!("<WidgetStyle name=\"w{i}\" styleID=\"0\"/>"))
        .collect();
    let xml = format!(
        "<NotepadPlus><LexerStyles><LexerType name=\"c\">{styles}</LexerType></LexerStyles><GlobalStyles>{widgets}</GlobalStyles></NotepadPlus>"
    );
    let started = std::time::Instant::now();
    let file = parse_stylers(&xml);
    assert_eq!(file.stylers.lexers[0].styles.len(), count);
    assert_eq!(file.stylers.widgets.len(), count);
    let written = file.to_bytes();
    assert_eq!(
        StylersFile::parse(&written).expect("written").stylers,
        file.stylers
    );
    let elapsed = started.elapsed();
    assert!(elapsed.as_secs() < 30, "took {elapsed:?}");
}

/// roxmltree checks each attribute against every earlier one of its element (`src/parse.rs`,
/// `process_attributes`): attributes are bounded per element and in all before parsing.
#[test]
fn attribute_counts_are_bounded_before_parsing() {
    let element = |count: usize| {
        let attributes: String = (0..count).map(|i| format!(" a{i}=\"v\"")).collect();
        format!("<NotepadPlus{attributes}/>")
    };
    let started = std::time::Instant::now();
    assert_eq!(
        StylersFile::parse(element(20_000).as_bytes()).err(),
        Some(FormatError::TooManyAttributes)
    );
    assert!(started.elapsed().as_secs() < 2, "refused before parsing");
    assert_eq!(
        StylersFile::parse(element(257).as_bytes()).err(),
        Some(FormatError::TooManyAttributes)
    );
    assert!(StylersFile::parse(element(256).as_bytes()).is_ok());
    // `>` and quotes inside values do not end the count early or late.
    assert!(StylersFile::parse(b"<NotepadPlus a='>\"' b=\"'>\"/>").is_ok());
    // In all: 4,000 elements of 255 attributes pass the per-element bound, not the total one.
    let many = format!(
        "<NotepadPlus>{}</NotepadPlus>",
        element(255).replace("NotepadPlus", "x").repeat(4_000)
    );
    assert_eq!(
        StylersFile::parse(many.as_bytes()).err(),
        Some(FormatError::TooManyAttributes)
    );
}

/// A start tag with no `>` before the end of the file is counted too: roxmltree reads every
/// attribute of it before it reports the missing end (`tokenizer.rs:591-633`).
#[test]
fn unterminated_tags_are_bounded_too() {
    let attributes =
        |count: usize| -> String { (0..count).map(|i| format!(" a{i}=\"\"")).collect() };
    assert_eq!(
        StylersFile::parse(format!("<NotepadPlus{}", attributes(257)).as_bytes()).err(),
        Some(FormatError::TooManyAttributes)
    );
    // Past the total: complete elements of 255 attributes, then an unfinished one.
    let many = format!(
        "<NotepadPlus>{}<x{}",
        format!("<x{}/>", attributes(255)).repeat(3_921),
        attributes(255)
    );
    assert_eq!(
        StylersFile::parse(many.as_bytes()).err(),
        Some(FormatError::TooManyAttributes)
    );
}

/// A reference to a surrogate or past U+10FFFF is refused with its position: roxmltree would
/// turn it into U+FFFD (`tokenizer.rs:988-995`) and pugixml writes the raw value
/// (`pugixml.cpp:2595-2602`), which a Rust string cannot hold.
#[test]
fn invalid_character_references_are_refused() {
    for reference in ["&#xD800;", "&#55296;", "&#x110000;", "&#1114112;"] {
        let in_attribute = format!("<NotepadPlus a=\"x{reference}\"/>");
        assert_eq!(
            StylersFile::parse(in_attribute.as_bytes()).err(),
            Some(FormatError::InvalidCharacterReference(17)),
            "{in_attribute}"
        );
        let in_text = format!("<NotepadPlus><x>ab{reference}</x></NotepadPlus>");
        assert_eq!(
            StylersFile::parse(in_text.as_bytes()).err(),
            Some(FormatError::InvalidCharacterReference(18)),
            "{in_text}"
        );
    }
    // The largest scalar value below the surrogates and the last one are fine, and so are the
    // control characters Notepad++ writes as `&#NN;` (`pugixml.cpp:4061-4068`), U+0000 included,
    // and U+FFFE and U+FFFF raw (`:1974`), in attributes, text and comments.
    assert!(StylersFile::parse(b"<NotepadPlus a=\"&#xD7FF;&#x10FFFF;\"/>").is_ok());
    let odd = "<NotepadPlus a=\"&#01;&#x1F;&#0;\u{FFFF}\"><x>&#31;\u{FFFE}</x><!--\u{FFFF}--></NotepadPlus>";
    assert!(LangsFile::parse(odd.as_bytes()).is_ok());
    // Read from the file, not roxmltree's masked copy, and `&#0;` ends the value: a save writes
    // back what pugixml would.
    let saved = StylersFile::parse(odd.as_bytes())
        .expect("reads")
        .to_bytes();
    assert_eq!(
        String::from_utf8(saved).expect("UTF-8"),
        "<?xml version=\"1.0\"?>\r\n<NotepadPlus a=\"&#01;&#31;\">\r\n    <x>&#31;\u{FFFE}</x>\r\n    <!--\u{FFFF}-->\r\n</NotepadPlus>\r\n"
    );
    let text = r#"<NotepadPlus><Languages><Language name="c" ext="a&#0;b"><Keywords name="instre1">k&#1;&#0;z</Keywords></Language></Languages></NotepadPlus>"#;
    let langs = parse_langs(text).langs;
    let c = langs.language("c").expect("c");
    assert_eq!((c.ext.as_str(), c.keywords[0].as_str()), ("a", "k\u{1}"));
}

/// A prefix no `xmlns:` declaration binds is refused by roxmltree's namespace resolution
/// (`parse.rs:1274-1284`) where pugixml keeps the name as written (`pugixml.cpp:3373-3401`); the
/// error names the prefix.
#[test]
fn undeclared_prefixes_are_typed_errors() {
    for (input, prefix) in [
        ("<NotepadPlus p:a=\"1\"/>", "p"),
        ("<NotepadPlus><q:E/></NotepadPlus>", "q"),
    ] {
        assert_eq!(
            StylersFile::parse(input.as_bytes()).err(),
            Some(FormatError::UndeclaredPrefix(prefix.into())),
            "{input}"
        );
        assert_eq!(
            LangsFile::parse(input.as_bytes()).err(),
            Some(FormatError::UndeclaredPrefix(prefix.into())),
            "{input}"
        );
    }
}

/// roxmltree keeps namespaces in a sorted vector and inserts each new one
/// (`lib.rs:721-733`), so tens of thousands of distinct declarations in descending order are
/// quadratic. They are counted before parsing: 1,024 in all.
#[test]
fn namespace_declarations_are_bounded_before_parsing() {
    let siblings = |count: usize| -> String {
        let children: String = (0..count)
            .rev()
            .map(|i| format!("<e xmlns:p=\"urn:{i:06}\"/>"))
            .collect();
        format!("<NotepadPlus>{children}</NotepadPlus>")
    };
    let started = std::time::Instant::now();
    assert_eq!(
        StylersFile::parse(siblings(60_000).as_bytes()).err(),
        Some(FormatError::TooManyNamespaceDeclarations)
    );
    assert!(started.elapsed().as_secs() < 2, "refused before parsing");
    assert!(StylersFile::parse(siblings(1_024).as_bytes()).is_ok());
    assert_eq!(
        StylersFile::parse(siblings(1_025).as_bytes()).err(),
        Some(FormatError::TooManyNamespaceDeclarations)
    );
    // The default namespace counts too; text that mentions xmlns does not.
    let defaults = format!(
        "<NotepadPlus>xmlns xmlns=\"\"{}</NotepadPlus>",
        "<e xmlns=\"urn:d\"/>".repeat(1_025)
    );
    assert_eq!(
        StylersFile::parse(defaults.as_bytes()).err(),
        Some(FormatError::TooManyNamespaceDeclarations)
    );
    let text = format!(
        "<NotepadPlus>{}</NotepadPlus>",
        " xmlns:p=\"x\"".repeat(2_000)
    );
    assert!(StylersFile::parse(text.as_bytes()).is_ok());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// SHA-256 (FIPS 180-4), as in `crates/uchardet/tests/vendored.rs`: npp_core takes no hashing
/// dependency.
fn sha256(message: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let mut padded = message.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&((message.len() as u64) * 8).to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (state, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *state = state.wrapping_add(value);
        }
    }

    let mut digest = [0u8; 32];
    for (out, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *out = word.to_be_bytes();
    }
    digest
}
