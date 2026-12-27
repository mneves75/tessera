//! Expectations worked by hand from `AutoCompletion.cpp` and `FunctionCallTip.cpp` at v8.9.9.
//! `c.xml` and `sql.xml` are Notepad++'s shipped files (`PowerEditor/installer/APIs`, v8.9.9).

use std::time::Instant;

use super::*;

const C_XML: &[u8] = include_bytes!("../../tests/fixtures/autoCompletion/c.xml");
const SQL_XML: &[u8] = include_bytes!("../../tests/fixtures/autoCompletion/sql.xml");
const CS_XML: &[u8] = include_bytes!("../../tests/fixtures/autoCompletion/cs.xml");

#[test]
fn multiword_keyword_splits_in_the_list() {
    // cs.xml:1013 "using static": Scintilla's list box splits the list at every space, and only
    // the piece holding the "\x1E" icon id keeps an icon (ListBox.cxx:511-535).
    let cs = parse(CS_XML).expect("cs.xml parses");
    assert_eq!(
        list(Some(&cs), "us", Source::ApiBrief),
        [
            w("ushort", K),
            w("using", K),
            w("using", None),
            w("static", K)
        ]
    );
    let all = list(Some(&cs), "u", Source::Api);
    let at = all.iter().position(|e| e.0 == "using").expect("using");
    assert_eq!(
        all[at..at + 3],
        [w("using", K), w("using", None), w("static", K)]
    );
}

const WORDS: WordSettings = WordSettings {
    ignore_numbers: true,
    normal_text: false,
};

fn c() -> Api {
    parse(C_XML).expect("c.xml parses")
}

fn sql() -> Api {
    parse(SQL_XML).expect("sql.xml parses")
}

/// `text` with the caret at its end.
fn list(api: Option<&Api>, text: &str, source: Source) -> Vec<(String, Option<Image>)> {
    completions(api, text, text.len(), source, WORDS)
        .into_iter()
        .map(|c| (c.word, c.image))
        .collect()
}

fn w(word: &str, image: Option<Image>) -> (String, Option<Image>) {
    (word.to_owned(), image)
}

const F: Option<Image> = Some(Image::Function);
const K: Option<Image> = Some(Image::Keyword);

fn tip(api: &Api, line: &str) -> Option<CallTip> {
    call_tip(api, line, line.len())
}

#[test]
fn environment_and_keywords() {
    let c = c();
    assert!(!c.ignore_case);
    assert_eq!(
        (c.start_func, c.stop_func, c.param_separator, c.terminal),
        (b'(', b')', b',', b';')
    );
    assert!(c.additional_word_chars.is_empty());
    assert_eq!(c.sorted.len(), 682);
    assert_eq!(c.max_len, 22);
    // Byte order: '#' before capitals before lowercase.
    assert_eq!(c.sorted[0].word, "#define");
    let fopen = c
        .keywords
        .iter()
        .find(|k| k.name == "fopen")
        .expect("fixture");
    assert_eq!(fopen.func, Func::Yes);
    assert_eq!(
        fopen.overloads,
        [Overload {
            ret_val: "FILE *".into(),
            descr: String::new(),
            params: vec!["const char *filename".into(), "const char *mode".into()],
        }]
    );
    assert!(sql().ignore_case);

    let custom = parse(
        br#"<NotepadPlus><AutoComplete><Environment ignoreCase="yes" startFunc="[]" stopFunc="]"
            paramSeparator=";" terminal="." additionalWordChar="$@" /><KeyWord name="a" /></AutoComplete></NotepadPlus>"#,
    )
    .expect("fixture");
    assert_eq!(
        (
            custom.start_func,
            custom.stop_func,
            custom.param_separator,
            custom.terminal
        ),
        (b'[', b']', b';', b'.')
    );
    assert_eq!(custom.additional_word_chars, b"$@");
}

#[test]
fn encodings() {
    let xml = r#"<?xml version="1.0" encoding="UTF-16"?><NotepadPlus><AutoComplete><KeyWord name="ça" /></AutoComplete></NotepadPlus>"#;
    let le: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let be: Vec<u8> = [0xfe, 0xff]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_be_bytes))
        .collect();
    let utf8 = r#"<NotepadPlus><AutoComplete><KeyWord name="ça" /></AutoComplete></NotepadPlus>"#;
    let bom: Vec<u8> = [0xef, 0xbb, 0xbf].into_iter().chain(utf8.bytes()).collect();
    for file in [le, be, bom] {
        assert_eq!(parse(&file).expect("fixture").keywords[0].name, "ça");
    }
}

#[test]
fn encodings_without_a_bom() {
    // pugixml guesses from the opening bytes (`pugixml.cpp:2064-2117`).
    let declared = r#"<?xml version="1.0"?><NotepadPlus><AutoComplete><KeyWord name="ça" /></AutoComplete></NotepadPlus>"#;
    let bare = r#"<NotepadPlus><AutoComplete><KeyWord name="ça" /></AutoComplete></NotepadPlus>"#;
    let utf16 = |s: &str, be: bool| -> Vec<u8> {
        s.encode_utf16()
            .flat_map(|u| if be { u.to_be_bytes() } else { u.to_le_bytes() })
            .collect()
    };
    let utf32 = |s: &str, bom: bool, be: bool| -> Vec<u8> {
        let chars = bom.then_some('\u{feff}').into_iter().chain(s.chars());
        chars
            .flat_map(|c| {
                if be {
                    u32::from(c).to_be_bytes()
                } else {
                    u32::from(c).to_le_bytes()
                }
            })
            .collect()
    };
    let latin1 = |s: &str| -> Vec<u8> {
        s.chars()
            .map(|c| u8::try_from(u32::from(c)).expect("latin1"))
            .collect()
    };
    let files = [
        utf16(declared, false),
        utf16(declared, true),
        utf16(bare, false),
        utf16(bare, true),
        utf32(declared, false, false),
        utf32(declared, false, true),
        utf32(bare, true, false),
        utf32(bare, true, true),
        latin1(&declared.replace("1.0\"", "1.0\" encoding=\"ISO-8859-1\"")),
        latin1(&declared.replace("1.0\"", "1.0\" encoding='Latin1'")),
    ];
    for (i, file) in files.iter().enumerate() {
        assert_eq!(
            parse(file)
                .map(|api| api.keywords[0].name.clone())
                .as_deref(),
            Some("ça"),
            "file {i}"
        );
    }
    // Any other declared encoding is read as UTF-8, as pugixml does.
    let cp1252 = latin1(&declared.replace("1.0\"", "1.0\" encoding=\"windows-1252\""));
    assert_eq!(
        parse(&cp1252)
            .map(|api| api.keywords[0].name.clone())
            .as_deref(),
        Some("\u{fffd}a")
    );
}

#[test]
fn every_shipped_file_reads() {
    // The 34 files of PowerEditor/installer/APIs at v8.9.9, copied unchanged. Each one must parse
    // and keep every KeyWord element outside a comment.
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/autoCompletion");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("fixtures")
        .map(|e| e.expect("entry").path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 34);
    for path in files {
        let bytes = std::fs::read(&path).expect("read");
        let text = String::from_utf8_lossy(&bytes);
        let mut outside = String::new();
        let mut rest = &*text;
        while let Some(at) = rest.find("<!--") {
            outside.push_str(&rest[..at]);
            rest = rest[at..].split_once("-->").map_or("", |(_, after)| after);
        }
        outside.push_str(rest);
        let expected = outside.matches("<KeyWord ").count() + outside.matches("<KeyWord/>").count();
        let api = parse(&bytes).unwrap_or_else(|| panic!("{} does not parse", path.display()));
        assert_eq!(api.keywords.len(), expected, "{}", path.display());
    }
}

#[test]
fn size_and_depth_limits() {
    let wrap = |inner: &str| {
        format!(
            "<NotepadPlus><AutoComplete><KeyWord name=\"a\" />{inner}</AutoComplete></NotepadPlus>"
        )
    };
    // MAX_FILE_BYTES, padded with spaces.
    let base = wrap("");
    let fill = |extra: usize| format!("{base}{}", " ".repeat(MAX_FILE_BYTES - base.len() + extra));
    assert!(parse(fill(0).as_bytes()).is_some());
    assert!(parse(fill(1).as_bytes()).is_none());
    // MAX_DEPTH elements deep counting NotepadPlus, AutoComplete and the outer KeyWord.
    let nest = |depth: usize| {
        let n = depth - 3;
        wrap(&format!(
            "<KeyWord name=\"b\">{}{}</KeyWord>",
            "<x>".repeat(n),
            "</x>".repeat(n)
        ))
    };
    assert!(parse(nest(MAX_DEPTH).as_bytes()).is_some());
    assert!(parse(nest(MAX_DEPTH + 1).as_bytes()).is_none());
    // A self-closing element counts at its own depth.
    let nest_empty = |depth: usize| {
        let n = depth - 4;
        wrap(&format!(
            "<KeyWord name=\"b\">{}<x/>{}</KeyWord>",
            "<x>".repeat(n),
            "</x>".repeat(n)
        ))
    };
    assert!(parse(nest_empty(MAX_DEPTH).as_bytes()).is_some());
    assert!(parse(nest_empty(MAX_DEPTH + 1).as_bytes()).is_none());
    // Known gap (EDIT-AC-1): files pugixml reads and roxmltree refuses.
    for inner in [r#"<KeyWord name="&nbsp;" />"#, r#"<KeyWord name="a&b" />"#] {
        assert!(parse(wrap(inner).as_bytes()).is_none(), "{inner}");
    }
    assert!(parse(format!("{} trailing", wrap("")).as_bytes()).is_none());
    assert!(parse(format!("<!DOCTYPE x [<!ENTITY e \"v\">]>{}", wrap("")).as_bytes()).is_none());
    // Comments, CDATA, processing instructions and quoted ">" do not nest.
    assert_eq!(
        nesting(r#"<a x="<b>" y='>'><!-- <c> --><![CDATA[<d>]]><?pi <e>?></a>"#),
        Some(1)
    );
    assert_eq!(nesting("<a><f/></a>"), Some(2));
    assert_eq!(nesting("<f />"), Some(1));
    assert_eq!(nesting("<a><b x='/'/></a>"), Some(2));
    assert_eq!(nesting("<a><!-- open"), None);
    // Far deeper fails fast and without exhausting the stack.
    let started = Instant::now();
    assert!(parse(nest(200_000).as_bytes()).is_none());
    assert!(started.elapsed().as_secs_f64() < 2.0);
}

#[test]
fn unusable_files() {
    // pugixml fails on an empty or malformed file, and setLanguage needs a first KeyWord.
    for file in [
        &b""[..],
        b"<NotepadPlus><AutoComplete><KeyWord name=\"a\"></AutoComplete></NotepadPlus>",
        b"<NotepadPlus><AutoComplete></AutoComplete></NotepadPlus>",
        b"<NotepadPlus><Other><KeyWord name=\"a\" /></Other></NotepadPlus>",
        b"<AutoComplete><KeyWord name=\"a\" /></AutoComplete>",
    ] {
        assert_eq!(parse(file), None, "{:?}", String::from_utf8_lossy(file));
    }
    // A KeyWord without a name is skipped; one with an empty name is not listed.
    let api = parse(
        br#"<NotepadPlus><AutoComplete><KeyWord /><KeyWord name="" /><KeyWord name="ab" /></AutoComplete></NotepadPlus>"#,
    )
    .expect("fixture");
    assert_eq!(api.keywords.len(), 2);
    // autocFunc hands Scintilla the keywords each followed by a space, so the list box ends in
    // an empty item (ListBox.cxx:531-535).
    assert_eq!(
        list(Some(&api), "a", Source::Api),
        [w("ab", K), w("", None)]
    );
}

#[test]
fn api_xml_completes_function() {
    let c = c();
    // Keywords only: case-sensitive prefix, sorted by bytes.
    assert_eq!(
        list(Some(&c), "x = fo", Source::ApiBrief),
        [w("fopen", F), w("for", K)]
    );
    assert_eq!(list(Some(&c), "x = FO", Source::ApiBrief), []);
    // The word stops at punctuation outside ASCII (SCI_WORDSTARTPOSITION), but takes letters.
    assert_eq!(
        list(Some(&c), "x。fo", Source::ApiBrief),
        [w("fopen", F), w("for", K)]
    );
    assert_eq!(list(Some(&c), "xéfo", Source::ApiBrief), []);
    assert_eq!(
        completions(Some(&c), "fo。x", 2, Source::ApiBrief, WORDS).len(),
        2
    );
    // With the document's words: "fo" at the caret needs a byte after it, so it is not one.
    // "for\x1E1001" sorts before "fork" because 0x1E is below 'k'.
    assert_eq!(
        list(Some(&c), "int fox; fork(); fo", Source::ApiAndWords),
        [w("fopen", F), w("for", K), w("fork", None), w("fox", None)]
    );
    // A document word equal to a keyword takes its icon and is listed once.
    assert_eq!(
        list(Some(&c), "printf(a); prin", Source::ApiAndWords),
        [w("printf", F)]
    );
    assert_eq!(
        list(Some(&c), "printf(a); prin", Source::Words),
        [w("printf", F)]
    );
    // autocFunc lists every keyword while the word is shorter than the longest one.
    assert_eq!(list(Some(&c), "f", Source::Api).len(), 683);
    assert_eq!(list(Some(&c), &"a".repeat(21), Source::Api).len(), 683);
    assert_eq!(list(Some(&c), &"a".repeat(22), Source::Api), []);
    assert_eq!(list(None, "f", Source::Api), []);

    // Case-insensitive file: the typed case is kept for document words, and a shorter word
    // sorts first, so "count" comes right before "COUNT".
    let sql = sql();
    let got = list(
        Some(&sql),
        "select count(*) from t; co",
        Source::ApiAndWords,
    );
    assert_eq!(got.len(), 31);
    let at = got.iter().position(|e| e.0 == "count").expect("fixture");
    assert_eq!(got[at + 1], w("COUNT", F));
    let brief = list(Some(&sql), "comm", Source::ApiBrief);
    assert_eq!(
        brief,
        [
            w("COMMENT", K),
            w("COMMIT", K),
            w("COMMITTED", K),
            w("COMMIT_CM", K)
        ]
    );
}

#[test]
fn sort_order() {
    // The `\x1E` suffix sorts too: a function before a keyword of the same name.
    let api = parse(
        br#"<NotepadPlus><AutoComplete><Environment ignoreCase="no" /><KeyWord name="ab" /><KeyWord name="ab" func="yes" /></AutoComplete></NotepadPlus>"#,
    )
    .expect("fixture");
    assert_eq!(
        list(Some(&api), "a", Source::Api),
        [w("ab", F), w("ab", K), w("", None)]
    );
    // Ignoring case, signed chars put bytes from 0x80 first; matching case, unsigned last.
    let xml = |ignore: &str| {
        format!(
            r#"<NotepadPlus><AutoComplete><Environment ignoreCase="{ignore}" /><KeyWord name="b" /><KeyWord name="éa" /><KeyWord name="Ab" /></AutoComplete></NotepadPlus>"#
        )
    };
    let words = |api: &Api| {
        api.sorted
            .iter()
            .map(|c| c.word.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        words(&parse(xml("yes").as_bytes()).expect("fixture")),
        ["éa", "Ab", "b"]
    );
    assert_eq!(
        words(&parse(xml("no").as_bytes()).expect("fixture")),
        ["Ab", "b", "éa"]
    );
}

#[test]
fn document_words() {
    // Everything up to one of the regex's stop bytes is the word, "-" included.
    assert_eq!(
        list(None, "fo-bar x.foo xfox fo", Source::Words),
        [w("fo-bar", None), w("foo", None)]
    );
    // The word at the caret, as far as it goes after the caret, is left out.
    let got: Vec<_> = completions(None, "foo fox", 6, Source::Words, WORDS)
        .into_iter()
        .map(|c| c.word)
        .collect();
    assert_eq!(got, ["foo"]);
    // Digits: ignored by default.
    assert_eq!(list(None, "123 1234 12", Source::Words), []);
    let digits = WordSettings {
        ignore_numbers: false,
        normal_text: false,
    };
    let got: Vec<_> = completions(None, "123 1234 12", 11, Source::Words, digits)
        .into_iter()
        .map(|c| c.word)
        .collect();
    assert_eq!(got, ["123", "1234"]);
    // Normal Text matches case; other languages without an API file do not.
    let text = "Foo foo fo";
    let normal = WordSettings {
        ignore_numbers: true,
        normal_text: true,
    };
    let got: Vec<_> = completions(None, text, text.len(), Source::Words, normal)
        .into_iter()
        .map(|c| c.word)
        .collect();
    assert_eq!(got, ["foo"]);
    assert_eq!(
        list(None, text, Source::Words),
        [w("Foo", None), w("foo", None)]
    );
    // No word before the caret.
    assert_eq!(list(None, "foo ", Source::Words), []);
    // A 256-byte word at the caret is too long.
    assert_eq!(
        list(None, &format!("{0}x {0}", "a".repeat(256)), Source::Words),
        []
    );
}

#[test]
fn calltip_param_index_and_overload_cycle() {
    let c = c();
    let mut fopen = tip(&c, "x = fopen(name, ").expect("fixture");
    assert_eq!((fopen.name.as_str(), fopen.param), ("fopen", 1));
    let shown = fopen.show().expect("overloads");
    assert_eq!(
        shown.text,
        "FILE * fopen (const char *filename, const char *mode)"
    );
    assert_eq!(shown.highlight, Some(36..52));
    assert_eq!(&shown.text[36..52], "const char *mode");

    // Nested calls, parentheses that are not calls, strings and the terminal.
    let cases: &[(&str, Option<(&str, usize)>)] = &[
        ("printf(\"%d\", strtol(s, &e, ", Some(("strtol", 2))),
        ("printf(\"%d\", strtol(s, &e, 10), ", Some(("printf", 2))),
        ("printf(\"a, (b\", ", Some(("printf", 1))),
        ("printf(\"a\\\"(\", ", Some(("printf", 1))),
        ("printf('(', ", Some(("printf", 1))),
        ("fopen((a, b), ", Some(("fopen", 1))),
        ("fopen (a", Some(("fopen", 0))),
        ("fopen(a; b, ", None),
        ("fopen(a) + b", None),
        ("foo(", None),
        // "for" has no func attribute.
        ("for (", None),
        // c.xml matches case.
        ("FOPEN(", None),
    ];
    for &(line, expected) in cases {
        let got = tip(&c, line).map(|t| (t.name, t.param));
        assert_eq!(got, expected.map(|(n, p)| (n.to_owned(), p)), "{line:?}");
    }
    // Before the caret only; the caret needs two bytes before it.
    assert_eq!(call_tip(&c, "fopen(a, b", 6).map(|t| t.param), Some(0));
    assert!(call_tip(&c, "f(", 1).is_none());

    // Overloads, in a case-insensitive file, with the name as typed.
    let sql = sql();
    let mut convert = tip(&sql, "select convert(x, ").expect("fixture");
    let descr = "converts a character string from one character set to another";
    let first = convert.show().expect("overloads");
    assert_eq!(
        first.text,
        format!("\u{1}1 of 2\u{2}CHAR convert (CHAR str, CHAR dest_char_set)\n{descr}")
    );
    assert_eq!(
        &first.text[first.highlight.clone().expect("fixture")],
        "CHAR dest_char_set"
    );
    convert.next_overload();
    assert_eq!(
        convert.show().expect("overloads").text,
        format!(
            "\u{1}2 of 2\u{2}CHAR convert (CHAR str, CHAR dest_char_set, CHAR source_char_set)\n{descr}"
        )
    );
    convert.next_overload();
    assert_eq!(convert.overload, 0);
    convert.prev_overload();
    assert_eq!(convert.overload, 1);
    convert.prev_overload();
    assert_eq!(convert.overload, 0);

    // Past the first overload's parameters: the second becomes current, but its parameters are
    // not the ones shown.
    let mut past = tip(&sql, "convert(a, b, c, ").expect("fixture");
    assert_eq!(past.param, 3);
    let shown = past.show().expect("overloads");
    assert_eq!(past.overload, 1);
    assert_eq!(
        shown.text,
        format!("\u{1}2 of 2\u{2}CHAR convert (CHAR str, CHAR dest_char_set)\n{descr}")
    );
    assert_eq!(shown.highlight, None);
}

#[test]
fn calltip_environment() {
    let api = parse(
        br#"<NotepadPlus><AutoComplete>
        <Environment ignoreCase="no" startFunc="[" stopFunc="]" paramSeparator=";" terminal="." additionalWordChar=":" />
        <KeyWord name="m:f" func="yes"><Overload retVal=""><Param name="a" /><Param /><Param name="b" /></Overload></KeyWord>
        <KeyWord name="g" func="no"><Overload retVal="int" /></KeyWord>
        <KeyWord name="h" /><KeyWord name="h" func="yes"><Overload retVal="int" /></KeyWord>
        <KeyWord name="k" func="yes"><Overload /></KeyWord>
        </AutoComplete></NotepadPlus>"#,
    )
    .expect("fixture");
    let mut f = tip(&api, "x m:f[1; ").expect("fixture");
    assert_eq!((f.name.as_str(), f.param), ("m:f", 1));
    // An empty retVal leaves the leading space; the nameless Param is gone.
    assert_eq!(f.show().expect("overloads").text, " m:f [a; b]");
    assert!(tip(&api, "m:f[1. ").is_none());
    assert!(tip(&api, "g[").is_none());
    // The first "h" has no func attribute, so the search goes on to the second.
    assert_eq!(tip(&api, "h[").map(|t| t.overloads.len()), Some(1));
    // No Overload with a retVal.
    assert!(tip(&api, "k[").is_none());
}

#[test]
fn long_keyword_and_long_line() {
    let long = "a".repeat(300);
    let xml = format!(
        r#"<NotepadPlus><AutoComplete><KeyWord name="{long}" func="yes"><Overload retVal="int"><Param name="x" /></Overload></KeyWord></AutoComplete></NotepadPlus>"#
    );
    let api = parse(xml.as_bytes()).expect("fixture");
    assert_eq!(api.max_len, 300);
    assert_eq!(list(Some(&api), "aa", Source::ApiBrief), [w(&long, F)]);
    // Line length plus 3 must stay under 256.
    let line = |len: usize| format!("{}f(", " ".repeat(len - 2));
    let api = parse(
        br#"<NotepadPlus><AutoComplete><KeyWord name="f" func="yes"><Overload retVal="int" /></KeyWord></AutoComplete></NotepadPlus>"#,
    )
    .expect("fixture");
    assert!(tip(&api, &line(252)).is_some());
    assert!(tip(&api, &line(253)).is_none());
    assert!(tip(&api, &format!("{long}(")).is_none());
}

#[test]
fn ten_thousand_keywords_stay_fast() {
    let mut xml = String::from("<NotepadPlus><AutoComplete>");
    for i in (0..10_000).rev() {
        xml.push_str(&format!(
            r#"<KeyWord name="kw{i:05}" func="yes"><Overload retVal="int"><Param name="a" /><Param name="b" /></Overload></KeyWord>"#
        ));
    }
    xml.push_str("</AutoComplete></NotepadPlus>");
    let document = "kw01 ".repeat(5_000) + "kw01";
    let started = Instant::now();
    let api = parse(xml.as_bytes()).expect("fixture");
    let got = completions(
        Some(&api),
        &document,
        document.len(),
        Source::ApiAndWords,
        WORDS,
    );
    let tip = call_tip(&api, "x = kw09999(1, ", 15).expect("fixture");
    let elapsed = started.elapsed();
    assert_eq!(got.len(), 1_000);
    assert_eq!(got[0].word, "kw01000");
    assert_eq!(api.sorted[9_999].word, "kw09999");
    assert_eq!(tip.param, 1);
    assert!(elapsed.as_secs_f64() < 2.0, "{elapsed:?}");
}

/// `getCursorFunction`'s state (`FunctionCallTip.cpp:277-299`): while the name before the caret
/// starts with the loaded one, the loaded function stays, with its overload, and only the
/// parameter moves; another name loads afresh at the first overload. A name with no function
/// is no call, but a longer name that starts with it is one with nothing to show.
#[test]
fn calltip_update_keeps_the_loaded_function() {
    let sql = sql();
    let mut loaded = None;
    // A new function loads at the first parameter, whatever the caret is on: `loadFunction`
    // resets `_currentParam` after `getCursorFunction` set it (`:276-307`, `:453-456`).
    assert!(update_call_tip(&sql, &mut loaded, "convert(a, ", 11));
    assert_eq!(loaded.as_ref().map(|tip| tip.param), Some(0));
    assert!(update_call_tip(&sql, &mut loaded, "convert(a, ", 11));
    let tip = loaded.as_mut().expect("loaded");
    tip.next_overload();
    assert_eq!((tip.param, tip.overload), (1, 1));
    // One more parameter: same function, same overload.
    assert!(update_call_tip(&sql, &mut loaded, "convert(a, b, ", 14));
    let tip = loaded.as_ref().expect("loaded");
    assert_eq!(
        (tip.name.as_str(), tip.param, tip.overload),
        ("convert", 2, 1)
    );
    // A name that starts with the loaded one keeps it, and its name, in either case here.
    assert!(update_call_tip(&sql, &mut loaded, "CONVERTX(", 9));
    let tip = loaded.as_ref().expect("loaded");
    assert_eq!(
        (tip.name.as_str(), tip.param, tip.overload),
        ("convert", 0, 1)
    );
    // Another name loads afresh.
    assert!(update_call_tip(&sql, &mut loaded, "ascii(", 6));
    let tip = loaded.as_ref().expect("loaded");
    assert_eq!((tip.name.as_str(), tip.overload), ("ascii", 0));
    // No call at the caret: no tip, and the loaded function stays.
    assert!(!update_call_tip(&sql, &mut loaded, "x", 1));
    assert_eq!(loaded.as_ref().map(|t| t.name.as_str()), Some("ascii"));

    let c = c();
    let mut loaded = None;
    assert!(!update_call_tip(&c, &mut loaded, "foo(", 4));
    assert!(update_call_tip(&c, &mut loaded, "foobar(", 7));
    let tip = loaded.as_mut().expect("loaded");
    assert!(tip.overloads.is_empty());
    assert_eq!(tip.show(), None, "nothing to show");
    tip.next_overload();
    tip.prev_overload();
    assert_eq!(tip.overload, 0);
}

/// `find_word` as first written: every position tried in turn. The jumping scan must find the
/// same words in the same order.
fn find_word_every_position(
    bytes: &[u8],
    prefix: &[u8],
    from: usize,
    match_case: bool,
) -> Option<Range<usize>> {
    const STOP: &[u8] = b" \t\n\r.,;:\"(){}=<>'+!?[]";
    let n = prefix.len();
    (from..bytes.len().saturating_sub(n)).find_map(|p| {
        let bow = (p == 0 || !is_word(bytes[p - 1])) && is_word(bytes[p]);
        let candidate = &bytes[p..p + n];
        let same = if match_case {
            candidate == prefix
        } else {
            candidate.eq_ignore_ascii_case(prefix)
        };
        if !bow || !same {
            return None;
        }
        let run = bytes[p + n..]
            .iter()
            .take_while(|b| !STOP.contains(b))
            .count();
        (run > 0).then_some(p..p + n + run)
    })
}

#[test]
fn word_scan_matches_every_position_scan() {
    const ALPHABET: &[u8] = b"aAbB_1 .\n-\xc3\xa9(";
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    for _ in 0..4000 {
        let len = next(60);
        let text: Vec<u8> = (0..len).map(|_| ALPHABET[next(ALPHABET.len())]).collect();
        let prefix: Vec<u8> = (0..1 + next(3)).map(|_| b"aAbB_1"[next(6)]).collect();
        for match_case in [false, true] {
            let (mut fast, mut slow) = (0, 0);
            loop {
                let a = find_word(&text, &prefix, fast, match_case);
                let b = find_word_every_position(&text, &prefix, slow, match_case);
                assert_eq!(a, b, "{text:?} {prefix:?} {match_case}");
                let Some(found) = a else { break };
                fast = found.end;
                slow = found.end;
            }
        }
    }
}
