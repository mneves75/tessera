//! FL-FIX-1: one fixture per rule file Notepad++ v8.9.9 ships. Each `<stem>.src` is a source
//! file written for that file's rules, and `<stem>.tree` is the tree the panel shows for it
//! (unsorted, so by position), written by reading the rules, never copied from Tessera's output.
//!
//! The tree format: one item per line, two spaces of indent per level, the label and then
//! ` :<line>` (1-based) of the position the item jumps to, or ` :-` for none.

use std::path::Path;

use npp_core::function_list::{
    Budget, Found, Item, MAX_ENTRIES, Rules, SHIPPED, Stopped, build_tree, filter, parse,
    parse_override_map, parse_rules, sort_by_name, sort_by_position,
};

/// A parse within the default budget, which every fixture fits.
fn found(rules: &Rules, text: &str) -> Vec<Found> {
    parse(rules, text, &Budget::default()).expect("within the budget")
}

fn render(items: &[Item], text: &str, depth: usize, out: &mut String) {
    for item in items {
        let line = item.pos.map_or("-".to_owned(), |pos| {
            (text.as_bytes()[..pos]
                .iter()
                .filter(|b| **b == b'\n')
                .count()
                + 1)
            .to_string()
        });
        out.push_str(&format!("{}{} :{}\n", "  ".repeat(depth), item.label, line));
        render(&item.children, text, depth + 1, out);
    }
}

fn tree_of(file: &str, source: &str) -> Vec<Item> {
    let xml = SHIPPED
        .iter()
        .find(|(name, _)| *name == file)
        .map(|(_, xml)| *xml)
        .unwrap_or_else(|| panic!("{file} is not shipped"));
    let rules = parse_rules(xml).unwrap_or_else(|| panic!("{file} does not load"));
    let mut tree = build_tree(&found(&rules, source));
    sort_by_position(&mut tree);
    tree
}

#[test]
fn every_shipped_rule_file_has_a_fixture_that_matches() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/function_list");
    let mut failures = Vec::new();
    for (file, _) in SHIPPED {
        if *file == "overrideMap.xml" {
            continue;
        }
        let stem = file.trim_end_matches(".xml");
        let source = std::fs::read_to_string(dir.join(format!("{stem}.src")))
            .unwrap_or_else(|_| panic!("no fixture source for {file}"));
        let expected = std::fs::read_to_string(dir.join(format!("{stem}.tree")))
            .unwrap_or_else(|_| panic!("no fixture tree for {file}"));
        let mut actual = String::new();
        render(&tree_of(file, &source), &source, 0, &mut actual);
        if actual != expected {
            failures.push(format!(
                "{file}\n--- expected\n{expected}--- actual\n{actual}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_shipped_override_map_names_the_four_udl_parsers() {
    let (_, xml) = SHIPPED
        .iter()
        .find(|(name, _)| *name == "overrideMap.xml")
        .expect("shipped");
    let map = parse_override_map(xml).expect("loads");
    // Every langID association is inside a comment (overrideMap.xml:15-107, :122-124).
    assert!(map.by_lang.is_empty());
    let udl: Vec<_> = map
        .udl
        .iter()
        .map(|(n, f)| (n.as_str(), f.as_str()))
        .collect();
    assert_eq!(
        udl,
        [
            ("KRL", "krl.xml"),
            ("NppExec", "nppexec.xml"),
            ("Sinumerik", "sinumerik.xml"),
            ("UniVerse BASIC", "universe_basic.xml"),
        ]
    );
    assert_eq!(map.rule_file(3, None).as_deref(), Some("cpp.xml"));
    // L_JS_EMBEDDED reads JavaScript's rules (functionListPanel.cpp:276-277).
    assert_eq!(
        map.rule_file(19, None).as_deref(),
        Some("javascript.js.xml")
    );
    assert_eq!(map.rule_file(15, Some("KRL")).as_deref(), Some("krl.xml"));
    assert_eq!(map.rule_file(15, Some("krl")), None);
    assert_eq!(map.rule_file(15, None), None);
}

#[test]
fn an_association_overrides_the_lexer_named_file() {
    let map = parse_override_map(
        r#"<NotepadPlus><functionList><associationMap>
            <association id="myphp2.xml" langID="1"/>
            <association id="" langID="2"/>
            <association id="u.xml" userDefinedLangName="Mine"/>
        </associationMap></functionList></NotepadPlus>"#,
    )
    .expect("loads");
    assert_eq!(map.rule_file(1, None).as_deref(), Some("myphp2.xml"));
    assert_eq!(map.rule_file(2, None).as_deref(), Some("c.xml"));
    assert_eq!(map.rule_file(15, Some("Mine")).as_deref(), Some("u.xml"));
    assert!(parse_override_map("<NotepadPlus/>").is_none());
    assert!(parse_override_map("not xml <").is_none());
}

/// `L_ESCSEQ` (95) and `L_STTXT` (96) are the last languages before `L_EXTERNAL` (97,
/// `Notepad_plus_msgs.h:27-44`), so they read their lexer-named files (`ScintillaEditView.cpp:201-202`).
/// `_parsers` holds `L_EXTERNAL + nbMaxUserDefined` (122) slots (`functionParser.h:136`, `:161`):
/// a `langID` of 121 is a language's, 122 is not, and UDLs fill slots 98 to 121, so the 25th is
/// dropped (`functionParser.cpp:285-299`).
#[test]
fn the_parser_table_ends_after_structured_text_and_24_udls() {
    let map = parse_override_map("<NotepadPlus><functionList/></NotepadPlus>").expect("loads");
    assert_eq!(map.rule_file(95, None).as_deref(), Some("escseq.xml"));
    assert_eq!(map.rule_file(96, None).as_deref(), Some("fcST.xml"));
    assert_eq!(
        map.rule_file(97, None),
        None,
        "L_EXTERNAL has no lexer file"
    );

    let mut xml = String::from(
        r#"<NotepadPlus><functionList><associationMap>
            <association id="st.xml" langID="96"/>
            <association id="last.xml" langID="121"/>
            <association id="past.xml" langID="122" userDefinedLangName="Past"/>"#,
    );
    for udl in 1..=24 {
        xml.push_str(&format!(
            r#"<association id="u{udl}.xml" userDefinedLangName="U{udl}"/>"#
        ));
    }
    xml.push_str("</associationMap></functionList></NotepadPlus>");
    let map = parse_override_map(&xml).expect("loads");
    assert_eq!(map.rule_file(96, None).as_deref(), Some("st.xml"));
    assert_eq!(map.by_lang.get(&121).map(String::as_str), Some("last.xml"));
    assert!(!map.by_lang.contains_key(&122), "past the table");
    assert_eq!(map.rule_file(15, Some("Past")).as_deref(), Some("past.xml"));
    assert_eq!(map.udl.len(), 24, "slots 98 to 121");
    assert_eq!(map.rule_file(15, Some("U23")).as_deref(), Some("u23.xml"));
    assert_eq!(
        map.rule_file(15, Some("U24")),
        None,
        "the 25th UDL has no slot"
    );
}

/// A `(?x)` rule keeps its line breaks: the `#` comment ends at the line's end
/// (`NppXml.h:89-91`, no `parse_wconv_attribute`). Normalizing the attribute would turn the
/// rest of the pattern into the comment and match every position.
#[test]
fn attribute_line_breaks_survive_so_free_spacing_comments_end() {
    let rules = parse_rules(
        "<NotepadPlus><functionList><parser id=\"t\">\
         <function mainExpr=\"(?x) # a comment&#10;\nfn\\x20\\w+\">\
         <functionName><nameExpr expr=\"\\w+$\"/></functionName></function>\
         </parser></functionList></NotepadPlus>",
    )
    .expect("loads");
    let found = found(&rules, "fn alpha\nfn beta\nend\n");
    let names: Vec<_> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta"]);
}

fn unit(main: &str, name: &[&str], comment: &str) -> npp_core::function_list::Rules {
    let names: String = name
        .iter()
        .map(|e| format!("<nameExpr expr=\"{e}\"/>"))
        .collect();
    parse_rules(&format!(
        "<NotepadPlus><functionList><parser id=\"t\" commentExpr=\"{comment}\">\
         <function mainExpr=\"{main}\"><functionName>{names}</functionName></function>\
         </parser></functionList></NotepadPlus>"
    ))
    .expect("loads")
}

/// A match that ends exactly at the end of its range is dropped (functionParser.cpp:412-413).
#[test]
fn a_match_ending_at_the_documents_end_is_dropped() {
    let rules = unit("def \\w+", &[], "");
    let names: Vec<_> = found(&rules, "def a\ndef b")
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["def a"]);
}

/// Searches ignore case (no `SCFIND_MATCHCASE`, functionParser.cpp:397).
#[test]
fn rules_match_without_regard_to_case() {
    let rules = unit("def \\w+", &["\\w+$"], "");
    let names: Vec<_> = found(&rules, "DEF Up\ndef low\n")
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["Up", "low"]);
}

/// The text after a comment starts one byte late (functionParser.cpp:688, :693): a function
/// right after a comment that ends with its line break loses its first letter.
#[test]
fn the_byte_after_a_comment_is_outside_every_zone() {
    let rules = unit("def \\w+", &["\\w+$"], "#[^\\n]*\\n");
    let names: Vec<_> = found(&rules, "#c\ndef a\ndef b\n")
        .into_iter()
        .map(|f| f.name)
        .collect();
    // The comment is 0..3; the zone after it starts at 4, "ef a".
    assert_eq!(names, ["b"]);
    let names: Vec<_> = found(&rules, "#c\n\ndef a\ndef b\n")
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["a", "b"]);
}

/// Names are cut at 1023 bytes (`ScintillaEditView.cpp:2733-2738`).
#[test]
fn a_name_is_cut_at_1023_bytes() {
    let rules = unit("def \\w+", &["\\w+$"], "");
    let long = "x".repeat(1500);
    let found = found(&rules, &format!("def {long}\n"));
    assert_eq!(found[0].name.len(), 1023);
}

/// A pattern Boost refuses finds nothing, and the panel still shows its (empty) root.
#[test]
fn an_invalid_pattern_finds_nothing() {
    let rules = unit("def (", &[], "");
    assert!(found(&rules, "def (\n").is_empty());
}

/// A rule file without an id, or not Notepad++'s layout, does not load (functionParser.cpp:191-208).
#[test]
fn a_rule_file_needs_its_layout_and_an_id() {
    assert!(
        parse_rules("<NotepadPlus><functionList><parser/></functionList></NotepadPlus>").is_none()
    );
    assert!(parse_rules("<NotepadPlus><parser id=\"x\"/></NotepadPlus>").is_none());
    assert!(parse_rules("").is_none());
    let rules =
        parse_rules("<NotepadPlus><functionList><parser id=\"x\"/></functionList></NotepadPlus>")
            .expect("loads");
    assert_eq!(rules.display_name, "x");
    assert!(rules.kind.is_none());
    assert!(found(&rules, "anything\n").is_empty());
}

/// Entries of one class share the root's first node of that name; sorting by name and the
/// search filter work as the panel's (functionListPanel.cpp:55-82, TreeView.cpp:713-756).
#[test]
fn the_tree_groups_by_class_sorts_and_filters() {
    let rules = unit("\\w+::\\w+", &["\\w+$"], "");
    let rules = npp_core::function_list::Rules {
        kind: match rules.kind {
            Some(npp_core::function_list::ParserKind::Unit(mut f)) => {
                f.class_name = vec!["^\\w+".to_owned()];
                Some(npp_core::function_list::ParserKind::Unit(f))
            }
            other => other,
        },
        ..rules
    };
    let text = "B::zed\nA::one\nB::alpha\n";
    let mut tree = build_tree(&found(&rules, text));
    let mut out = String::new();
    render(&tree, text, 0, &mut out);
    assert_eq!(out, "B :1\n  zed :1\n  alpha :3\nA :2\n  one :2\n");
    sort_by_name(&mut tree);
    out.clear();
    render(&tree, text, 0, &mut out);
    assert_eq!(out, "A :2\n  one :2\nB :1\n  alpha :3\n  zed :1\n");
    let hits: Vec<_> = filter(&tree, "E").into_iter().map(|i| i.label).collect();
    assert_eq!(hits, ["one", "zed"]);
    assert!(filter(&tree, "B").is_empty(), "class nodes are not leaves");
}

/// A file's language comes from its extension as `langs.model.xml` lists them; the first
/// language that lists an extension owns it (`.tex` is LaTeX's, `langs.model.xml:337`, `:590`).
#[test]
fn an_extension_names_its_languages_parser() {
    use npp_core::formats::langs::LangType;
    use npp_core::function_list::lang_from_extension;
    let name = |ext| lang_from_extension(ext).map(|lang| LangType::ALL[lang].lang_name());
    assert_eq!(name("py"), Some("python"));
    assert_eq!(name("H"), Some("cpp"));
    assert_eq!(name("tex"), Some("latex"));
    assert_eq!(name("js"), Some("javascript.js"));
    assert_eq!(name("pas"), Some("pascal"));
    assert_eq!(name("rs"), Some("rust"));
    // Plain text is a language too (`langs.model.xml:8`); it ships no parser.
    assert_eq!(name("txt"), Some("normal"));
    assert_eq!(name("zzz"), None);
    assert_eq!(name(""), None);
}

/// The caret's entry: the last leaf, in tree order, whose line is the caret's or above it
/// (functionListPanel.cpp:374-436); none when the caret is above every leaf.
#[test]
fn the_caret_marks_the_nearest_entry_above_it() {
    use npp_core::function_list::mark;
    let rules = unit("def \\w+", &["\\w+$"], "");
    let text = "def a\n\ndef b\nx\n";
    let tree = build_tree(&found(&rules, text));
    let line = |pos: usize| {
        text.as_bytes()[..pos]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
    };
    assert_eq!(mark(&tree, 0, line), Some(vec![0]));
    assert_eq!(mark(&tree, 1, line), Some(vec![0]));
    assert_eq!(mark(&tree, 3, line), Some(vec![1]));
    let tree = build_tree(&found(&rules, "\ndef a\nx\n"));
    assert_eq!(mark(&tree, 0, |_| 1), None);
}

/// FL-RUN-6: a parse that needs more searching than its budget, or finds more than
/// `MAX_ENTRIES`, or is cancelled, reports why instead of a partial list.
#[test]
fn a_parse_stops_at_its_budget_and_when_cancelled() {
    let rules = unit("def \\w+", &["\\w+$"], "");
    let text = "def a\n".repeat(100);
    assert_eq!(found(&rules, &text).len(), 100);
    let tight = Budget {
        bytes: 50,
        ..Budget::default()
    };
    assert_eq!(parse(&rules, &text, &tight), Err(Stopped::OverBudget));
    let few = Budget {
        entries: 99,
        ..Budget::default()
    };
    assert_eq!(parse(&rules, &text, &few), Err(Stopped::OverBudget));
    let cancelled = std::sync::atomic::AtomicBool::new(true);
    let budget = Budget {
        cancel: Some(&cancelled),
        ..Budget::default()
    };
    assert_eq!(parse(&rules, &text, &budget), Err(Stopped::Cancelled));
    let many = "def a\n".repeat(MAX_ENTRIES + 1);
    assert_eq!(
        parse(&rules, &many, &Budget::default()),
        Err(Stopped::OverBudget)
    );
}
