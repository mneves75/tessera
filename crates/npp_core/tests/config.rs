//! `config.xml` (docs/spec/02-formats/config.md, CFG-*): the v8.9.9 layout fixture, every row read
//! and written, unknowns kept, the reader's rules, bounds, and a round-trip property.

use npp_core::formats::FormatError;
use npp_core::formats::config::{
    Config, ENTRIES, FIELDS, MAX_FIND_FILTERS, MAX_RECENT_FILES, Rule,
};

const LAYOUT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/config/v899-layout.xml"
);

fn layout() -> String {
    std::fs::read_to_string(LAYOUT).expect("fixture")
}

fn parse(xml: &str) -> Config {
    Config::parse(xml.as_bytes()).expect("parses")
}

fn written(config: &Config) -> String {
    String::from_utf8(config.to_bytes()).expect("UTF-8")
}

fn gui(entries: &str) -> String {
    format!("<NotepadPlus><GUIConfigs>{entries}</GUIConfigs></NotepadPlus>")
}

/// The `name="value"` pairs and the text of each one-line `<GUIConfig …>` of the fixture.
/// A fixture entry: its name, its attributes, its text.
type FixtureEntry = (String, Vec<(String, String)>, Option<String>);

fn fixture_entries(xml: &str) -> Vec<FixtureEntry> {
    let mut entries = Vec::new();
    for line in xml.lines().map(str::trim) {
        let Some(rest) = line.strip_prefix("<GUIConfig ") else {
            continue;
        };
        let (head, text) = match rest.split_once('>') {
            Some((head, tail)) if !head.ends_with('/') => {
                (head, tail.strip_suffix("</GUIConfig>").map(str::to_owned))
            }
            _ => (rest.trim_end_matches("/>"), None),
        };
        let mut pairs = Vec::new();
        let mut cursor = head;
        while let Some((name, tail)) = cursor.split_once("=\"") {
            let (value, tail) = tail.split_once('"').expect("closing quote");
            pairs.push((name.trim().to_owned(), value.to_owned()));
            cursor = tail;
        }
        let name = pairs.remove(0).1;
        entries.push((name, pairs, text.filter(|t| !t.is_empty())));
    }
    entries
}

/// CFG-FIX-1: v8.9.9's own layout comments, read: every attribute and text they show is a known
/// field and reads as shown, except where the reader changes it.
#[test]
fn layout_fixture_reads_as_documented() {
    let xml = layout();
    let config = parse(&xml);
    let entries = fixture_entries(&xml);
    assert_eq!(entries.len(), 51, "every GUIConfig of the fixture");
    let mut unknown = Vec::new();
    for (entry, pairs, text) in &entries {
        if entry == "DockingManager" {
            continue;
        }
        for (attr, value) in pairs {
            let Some(read) = config.value(entry, Some(attr)) else {
                unknown.push(format!("{entry}.{attr}"));
                continue;
            };
            let expected = match (entry.as_str(), attr.as_str()) {
                // `Parameters.cpp:6567-6571`: off on the UTF-8 system code page.
                ("NewDocDefaultSettings", "openAnsiAsUTF8") => "no",
                _ => value,
            };
            assert_eq!(read, expected, "{entry}.{attr}");
        }
        if let Some(text) = text {
            assert_eq!(
                config.value(entry, None),
                Some(text.as_str()),
                "{entry} text"
            );
        }
    }
    assert_eq!(unknown, Vec::<String>::new(), "fields the table lacks");
    assert_eq!(config.find_lists.paths, ["C:\\src"]);
    assert_eq!(config.recent_files, ["C:\\src\\a.txt"]);
}

/// CFG-WRITE-1: writing what was read and reading it back changes nothing, and a second write is
/// byte-identical.
#[test]
fn layout_fixture_round_trips() {
    let config = parse(&layout());
    let once = written(&config);
    let again = parse(&once);
    for field in FIELDS {
        assert_eq!(
            again.value(field.entry, field.attr),
            config.value(field.entry, field.attr),
            "{field:?}"
        );
    }
    assert_eq!(written(&again), once);
    assert!(
        once.contains("<GUIConfig name=\"DockingManager\""),
        "{once}"
    );
}

/// A value the reader takes for `field`, other than its default.
fn sample(index: usize) -> &'static str {
    let field = &FIELDS[index];
    let pick = |a: &'static str, b: &'static str| if field.default == a { b } else { a };
    match (field.entry, field.attr, field.rule) {
        ("noUpdate", None, _) => "yes",
        ("noUpdate", Some("autoUpdateMode"), _) => "2",
        ("NewDocDefaultSettings", Some("format"), _) => "0",
        ("NewDocDefaultSettings", Some("encoding"), _) => "2",
        ("NewDocDefaultSettings", Some("openAnsiAsUTF8"), _) => "no",
        ("langsExcluded", Some(a), _) if a.starts_with("gr") => "1",
        ("delimiterSelection", Some(a), _) if a.ends_with("Delimiter") => "91",
        ("DarkMode", Some("colorTone"), _) => "32",
        ("DarkMode", Some("darkThemeName"), _) => "Night.xml",
        ("ScintillaPrimaryView", Some("isChangeHistoryEnabled"), _) => "3",
        ("ScintillaPrimaryView", Some("currentLineIndicator"), _) => "2",
        ("ScintillaPrimaryView", Some("edgeMultiColumnPos"), _) => "80 120 ",
        ("ScintillaPrimaryView", Some("columnSel2MultiEdit"), _) => "no",
        ("FindHistory", Some(_), Rule::Special) => "5",
        ("History", Some("customLength"), _) => "40",
        ("TabSetting", Some("size"), _) => "8",
        ("URL", None, _) => "0",
        (_, _, Rule::Bool { yes, no, .. }) => pick(yes, no),
        (_, _, Rule::Range { .. } | Rule::Clamp { .. }) => match field.default {
            // A value inside every row's range other than its default.
            "1" => "2",
            "0" => "1",
            "2" => "1",
            "3" => "1",
            "4" => "3",
            "10" => "7",
            "150" => "120",
            "200" => "300",
            "1024" => "512",
            other => panic!("no sample for {field:?} default {other}"),
        },
        (_, _, Rule::Int { .. } | Rule::Word | Rule::I64 | Rule::U64 | Rule::Stoi) => {
            pick("7", "9")
        }
        (_, _, Rule::Str { .. } | Rule::NonEmpty | Rule::Text) => "a b&c",
        (_, _, Rule::Choice { map, .. }) => map
            .iter()
            .map(|(_, to)| *to)
            .find(|to| *to != field.default)
            .expect("another choice"),
        (_, _, Rule::Special) => panic!("no sample for {field:?}"),
    }
}

/// CFG-ROW-1: every row is written and read back: a value set on a default model survives a
/// write and a read, and no other row changes.
#[test]
fn every_row_is_read_and_written() {
    let defaults = Config::default();
    for (index, field) in FIELDS.iter().enumerate() {
        let value = sample(index);
        let mut config = Config::default();
        assert!(config.set(field.entry, field.attr, value), "{field:?}");
        assert_eq!(
            config.value(field.entry, field.attr),
            Some(value),
            "set {field:?}"
        );
        let back = parse(&written(&config));
        for (other_index, other) in FIELDS.iter().enumerate() {
            let expected = if other_index == index {
                Some(value)
            } else {
                defaults.value(other.entry, other.attr)
            };
            // Two rows are written from others: `noUpdate`'s text from autoUpdateMode, and
            // columnSel2MultiEdit with multiSelection.
            let derived = (field.entry, field.attr) == ("noUpdate", None)
                || ((field.attr, other.attr)
                    == (Some("multiSelection"), Some("columnSel2MultiEdit")));
            if derived {
                continue;
            }
            assert_eq!(
                back.value(other.entry, other.attr),
                expected,
                "{other:?} after setting {field:?}"
            );
        }
    }
    let mut off = Config::default();
    off.set("noUpdate", None, "yes");
    assert_eq!(off.value("noUpdate", Some("autoUpdateMode")), Some("0"));
    assert!(written(&off).contains(">yes</GUIConfig>"));
    let mut single = Config::default();
    single.set("ScintillaPrimaryView", Some("multiSelection"), "no");
    assert_eq!(
        single.value("ScintillaPrimaryView", Some("columnSel2MultiEdit")),
        Some("no")
    );
}

/// The defaults write every entry, in the writer's order, each once.
#[test]
fn defaults_write_every_entry_in_order() {
    let xml = written(&Config::default());
    let mut at = 0;
    for entry in ENTRIES.iter().filter(|e| !e.root) {
        if entry.name == "shortcutsXmlHMAC" {
            assert!(
                !xml.contains("shortcutsXmlHMAC"),
                "empty HMAC is not written"
            );
            continue;
        }
        let needle = format!("<GUIConfig name=\"{}\"", entry.name);
        let found = xml[at..]
            .find(&needle)
            .unwrap_or_else(|| panic!("{needle}"));
        at += found + needle.len();
    }
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<NotepadPlus>"));
    assert!(xml.contains("<ProjectPanel id=\"2\" workSpaceFile=\"\" />"));
}

/// CFG-WRITE-2: what the model does not hold survives: unknown entries, attributes and children,
/// other top-level elements, comments, the root's attributes, and repeated sections.
#[test]
fn unknowns_round_trip() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<!-- top comment -->
<NotepadPlus future="1">
    <FileBrowser latestSelectedItem="C:\x"><root foldername="C:\x" /></FileBrowser>
    <GUIConfigs extra="2">
        <!-- inside -->
        <GUIConfig name="TabSetting" size="8" later="yes"><Sub a="b" /></GUIConfig>
        <GUIConfig name="LaterEntry" x="1">text</GUIConfig>
        <GUIConfig unnamed="yes" />
        <GUIConfig name="DockingManager" leftWidth="1"><PluginDlg pluginName="p" id="0" /></GUIConfig>
    </GUIConfigs>
    <FindHistory nbMaxFindHistoryFind="2" later="3"><Find name="a" /><Other /></FindHistory>
    <History nbMaxFile="5" soon="4"><File filename="f" /><Note /></History>
    <ProjectPanels id="9"><ProjectPanel id="1" workSpaceFile="w" /><X /></ProjectPanels>
    <FindHistory second="yes" />
</NotepadPlus>
"#;
    let config = parse(xml);
    let out = written(&config);
    for kept in [
        "<!-- top comment -->",
        "<NotepadPlus future=\"1\">",
        "<FileBrowser latestSelectedItem=\"C:\\x\">",
        "<GUIConfigs extra=\"2\">",
        "<!-- inside -->",
        "later=\"yes\"",
        "<Sub a=\"b\" />",
        "<GUIConfig name=\"LaterEntry\" x=\"1\">text</GUIConfig>",
        "<GUIConfig unnamed=\"yes\" />",
        "<PluginDlg pluginName=\"p\" id=\"0\" />",
        "later=\"3\"",
        "<Other />",
        "soon=\"4\"",
        "<Note />",
        "<ProjectPanels id=\"9\">",
        "<X />",
        "<FindHistory second=\"yes\" />",
    ] {
        assert!(out.contains(kept), "{kept} lost:\n{out}");
    }
    assert_eq!(config.value("TabSetting", Some("size")), Some("8"));
    assert_eq!(config.find_lists.finds, ["a"]);
    assert_eq!(config.workspace_files[1], "w");
    assert_eq!(written(&parse(&out)), out, "stable");
}

/// The reader's rules, each against its `Parameters.cpp` lines (CFG-READ-*).
#[test]
fn reader_rules_follow_parameters_cpp() {
    let value = |xml: &str, entry: &str, attr: Option<&str>| {
        parse(&gui(xml))
            .value(entry, attr)
            .expect("field")
            .to_owned()
    };
    // `:6118-6166`: one missing TabBar flag keeps all thirteen.
    let partial = r#"<GUIConfig name="TabBar" dragAndDrop="no" />"#;
    assert_eq!(value(partial, "TabBar", Some("dragAndDrop")), "yes");
    // `:6243`: the old misspelling is read.
    assert_eq!(
        value(
            r#"<GUIConfig name="MaitainIndent">2</GUIConfig>"#,
            "MaintainIndent",
            None
        ),
        "2"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="MaintainIndent">yes</GUIConfig>"#,
            "MaintainIndent",
            None
        ),
        "1"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="MaintainIndent">9</GUIConfig>"#,
            "MaintainIndent",
            None
        ),
        "1"
    );
    // `:6311-6336`: stoi; not a number is 2, out of range keeps.
    assert_eq!(
        value(r#"<GUIConfig name="URL">4x</GUIConfig>"#, "URL", None),
        "4"
    );
    assert_eq!(
        value(r#"<GUIConfig name="URL">zz</GUIConfig>"#, "URL", None),
        "2"
    );
    assert_eq!(
        value(r#"<GUIConfig name="URL">9</GUIConfig>"#, "URL", None),
        "2"
    );
    // `:6429-6431`.
    assert_eq!(
        value(
            r#"<GUIConfig name="TabSetting" size="0" />"#,
            "TabSetting",
            Some("size")
        ),
        "4"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="TabSetting" size="-5" />"#,
            "TabSetting",
            Some("size")
        ),
        "-5"
    );
    // `:6432`: replaceBySpace has no default argument: absent is "no".
    assert_eq!(
        value(
            r#"<GUIConfig name="TabSetting" />"#,
            "TabSetting",
            Some("replaceBySpace")
        ),
        "no"
    );
    // `:6909-6914`: 200 is taken, and written as 200 (CFG-DEV-2; Notepad++ writes -56).
    assert_eq!(
        value(
            r#"<GUIConfig name="delimiterSelection" leftmostDelimiter="200" />"#,
            "delimiterSelection",
            Some("leftmostDelimiter")
        ),
        "200"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="delimiterSelection" leftmostDelimiter="0" />"#,
            "delimiterSelection",
            Some("leftmostDelimiter")
        ),
        "40"
    );
    // `:6442-6470`: the rectangle is all or nothing.
    let rect = r#"<GUIConfig name="AppPosition" x="5" y="6" width="7" />"#;
    assert_eq!(value(rect, "AppPosition", Some("x")), "0");
    // `:6276-6288`: SmartHighLight reads nothing without a first child.
    assert_eq!(
        value(
            r#"<GUIConfig name="SmartHighLight" matchCase="yes" />"#,
            "SmartHighLight",
            Some("matchCase")
        ),
        "no"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="SmartHighLight" matchCase="yes">no</GUIConfig>"#,
            "SmartHighLight",
            Some("matchCase")
        ),
        "yes"
    );
    // `:6585-6714`, `:8473-8476`: gr12 keeps only L_STTXT (96).
    assert_eq!(
        value(
            r#"<GUIConfig name="langsExcluded" gr12="255" />"#,
            "langsExcluded",
            Some("gr12")
        ),
        "1"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="langsExcluded" gr3="300" />"#,
            "langsExcluded",
            Some("gr3")
        ),
        "0"
    );
    // `:6783-6800`: triggerFromNbChar clamps, autoCAction out of range keeps.
    assert_eq!(
        value(
            r#"<GUIConfig name="auto-completion" triggerFromNbChar="40" />"#,
            "auto-completion",
            Some("triggerFromNbChar")
        ),
        "9"
    );
    assert_eq!(
        value(
            r#"<GUIConfig name="auto-completion" autoCAction="7" />"#,
            "auto-completion",
            Some("autoCAction")
        ),
        "3"
    );
    // `:6980-6987`: the old option, consumed and not written back.
    let old = r#"<GUIConfig name="Searching" stopFillingFindField="yes" />"#;
    assert_eq!(
        value(old, "Searching", Some("fillFindFieldWithSelected")),
        "no"
    );
    assert!(!written(&parse(&gui(old))).contains("stopFillingFindField"));
    // `:7252-7262`.
    let old = r#"<GUIConfig name="ScintillaPrimaryView" currentLineHilitingShow="hide" currentLineIndicator="2" />"#;
    assert_eq!(
        value(old, "ScintillaPrimaryView", Some("currentLineIndicator")),
        "0"
    );
    // `Common.cpp:851-880`: a bad character empties the edges; five digits are skipped.
    let edges = |v: &str| {
        value(
            &format!(r#"<GUIConfig name="ScintillaPrimaryView" edgeMultiColumnPos="{v}" />"#),
            "ScintillaPrimaryView",
            Some("edgeMultiColumnPos"),
        )
    };
    assert_eq!(edges("80  0120 99999"), "80 120 ");
    assert_eq!(edges("80,120"), "");
    // `:7043-7049`.
    assert_eq!(
        value(
            r#"<GUIConfig name="DarkMode" colorTone="7" />"#,
            "DarkMode",
            Some("colorTone")
        ),
        "0"
    );
    // `:6845-6869`: autoUpdateMode wins over the text, clamped.
    assert_eq!(
        value(
            r#"<GUIConfig name="noUpdate" autoUpdateMode="9">yes</GUIConfig>"#,
            "noUpdate",
            Some("autoUpdateMode")
        ),
        "2"
    );
    // `:6937-6946`: an empty HMAC is not taken.
    assert_eq!(
        value(
            r#"<GUIConfig name="shortcutsXmlHMAC" value="" />"#,
            "shortcutsXmlHMAC",
            Some("value")
        ),
        ""
    );
    let hmac = r#"<GUIConfig name="shortcutsXmlHMAC" value="ab12" />"#;
    assert!(
        written(&parse(&gui(hmac)))
            .contains(r#"<GUIConfig name="shortcutsXmlHMAC" value="ab12" />"#)
    );
    // A repeated entry: the later one wins, one is written.
    let twice = r#"<GUIConfig name="Caret" width="2" /><GUIConfig name="Caret" width="3" />"#;
    assert_eq!(value(twice, "Caret", Some("width")), "3");
    assert_eq!(
        written(&parse(&gui(twice)))
            .matches("name=\"Caret\"")
            .count(),
        1
    );
    // The later layout's incrementalSearchBarAtTop in FindHistory (00-overview).
    let later = r#"<NotepadPlus><FindHistory incrementalSearchBarAtTop="yes" /></NotepadPlus>"#;
    let config = parse(later);
    assert_eq!(
        config.value("Searching", Some("incrementalSearchBarAtTop")),
        Some("yes")
    );
    assert!(!written(&config).contains("FindHistory incrementalSearchBarAtTop"));
    // `:3765-3766`.
    let history = r#"<NotepadPlus><History customLength="900" nbMaxFile="99" /></NotepadPlus>"#;
    let config = parse(history);
    assert_eq!(config.value("History", Some("customLength")), Some("259"));
    assert_eq!(config.value("History", Some("nbMaxFile")), Some("30"));
}

/// Bounded reads: the lists stop where Notepad++'s readers stop, and the other formats' caps hold.
#[test]
fn reads_are_bounded() {
    let files: String = (0..40)
        .map(|i| format!(r#"<File filename="f{i}" />"#))
        .collect();
    let filters: String = (0..40)
        .map(|i| format!(r#"<Filter name="{i}" />"#))
        .collect();
    let xml = format!(
        r#"<NotepadPlus><History>{files}<File filename="" /></History><FindHistory nbMaxFindHistoryFilter="99">{filters}</FindHistory><FindHistory2 /></NotepadPlus>"#
    );
    let config = parse(&xml);
    assert_eq!(config.recent_files.len(), MAX_RECENT_FILES);
    assert_eq!(config.find_lists.filters.len(), MAX_FIND_FILTERS);
    // `:3934`: a zero bound reads no list.
    let none = parse(
        r#"<NotepadPlus><FindHistory nbMaxFindHistoryFind="0"><Find name="a" /></FindHistory></NotepadPlus>"#,
    );
    assert!(none.find_lists.finds.is_empty());

    let huge = vec![b' '; npp_core::formats::MAX_FILE_BYTES + 1];
    assert!(matches!(
        Config::parse(&huge),
        Err(FormatError::TooLarge(_))
    ));
    let deep = format!(
        "<NotepadPlus>{}{}</NotepadPlus>",
        "<a>".repeat(100),
        "</a>".repeat(100)
    );
    assert_eq!(
        Config::parse(deep.as_bytes()).err(),
        Some(FormatError::TooDeep)
    );
    assert_eq!(
        Config::parse(b"<Other />").err(),
        Some(FormatError::WrongRoot)
    );
    assert!(matches!(
        Config::parse(b"<NotepadPlus>"),
        Err(FormatError::Xml(_))
    ));
    assert_eq!(Config::parse(b"\xff\xfe").err(), Some(FormatError::NotUtf8));
}

/// CFG-PROP-1: for files built from random raw values (valid, invalid, absent, repeated entries,
/// unknown attributes), a write then a read gives the same model, and writing is idempotent.
#[test]
fn round_trip_property() {
    const RAW: &[&str] = &[
        "yes",
        "no",
        "show",
        "hide",
        "docked",
        "undocked",
        "0",
        "1",
        "2",
        "3",
        "-1",
        "7",
        "200",
        "99999999999",
        "abc",
        "",
        " 5",
        "box",
        "indent",
        "large2",
        "auto",
        "80 120",
        "&lt;&amp;",
        "é ü",
        "\u{1F600}",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for _ in 0..300 {
        let mut entries = String::new();
        for entry in ENTRIES.iter().filter(|e| !e.root) {
            for _ in 0..next(3) {
                let mut attrs = String::new();
                let mut text = String::new();
                for field in FIELDS.iter().filter(|f| f.entry == entry.name) {
                    if next(3) == 0 {
                        continue;
                    }
                    let raw = RAW[next(RAW.len())];
                    match field.attr {
                        Some(attr) => attrs.push_str(&format!(r#" {attr}="{raw}""#)),
                        None => text = raw.to_owned(),
                    }
                }
                if next(4) == 0 {
                    attrs.push_str(r#" unknownAttr="u""#);
                }
                entries.push_str(&format!(
                    r#"<GUIConfig name="{}"{attrs}>{text}</GUIConfig>"#,
                    entry.name
                ));
            }
        }
        let mut find = String::new();
        for field in FIELDS.iter().filter(|f| f.entry == "FindHistory") {
            if next(2) == 0 {
                find.push_str(&format!(
                    r#" {}="{}""#,
                    field.attr.expect("attribute"),
                    RAW[next(RAW.len())]
                ));
            }
        }
        let xml = format!(
            r#"<NotepadPlus><FindHistory{find}><Path name="p" /><Find name="f" /></FindHistory><GUIConfigs>{entries}</GUIConfigs><History nbMaxFile="{}"><File filename="x" /></History></NotepadPlus>"#,
            RAW[next(RAW.len())]
        );
        let first = parse(&xml);
        let once = written(&first);
        let second = parse(&once);
        for field in FIELDS {
            assert_eq!(
                second.value(field.entry, field.attr),
                first.value(field.entry, field.attr),
                "{field:?} in\n{xml}"
            );
        }
        assert_eq!(second.find_lists, first.find_lists);
        assert_eq!(second.recent_files, first.recent_files);
        assert_eq!(written(&second), once, "idempotent for\n{xml}");
    }
}

/// CFG-FIELD-1: the field table of `docs/spec/02-formats/config.md` is `FIELDS`;
/// `TESSERA_UPDATE_CONFIG_DOC=1` rewrites it.
#[test]
fn config_doc_is_current() {
    const BEGIN: &str = "<!-- fields:begin -->\n";
    const END: &str = "<!-- fields:end -->";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/spec/02-formats/config.md"
    );
    let doc = std::fs::read_to_string(path).expect("config.md");
    let start = doc.find(BEGIN).expect("begin marker") + BEGIN.len();
    let end = doc.find(END).expect("end marker");
    let rows = npp_core::formats::config::doc_rows();
    if std::env::var_os("TESSERA_UPDATE_CONFIG_DOC").is_some() {
        let updated = format!("{}{rows}{}", &doc[..start], &doc[end..]);
        std::fs::write(path, updated).expect("write config.md");
        return;
    }
    assert_eq!(
        &doc[start..end],
        rows,
        "config.md is stale: run with TESSERA_UPDATE_CONFIG_DOC=1"
    );
    assert_eq!(rows.lines().count(), FIELDS.len() + 2, "one row per field");
}

/// CFG-DEV-5: a new document's EOL is `osdefault` when absent or out of range, and that is Unix
/// on macOS (ENC-EOL-1); 0, 1 and 2 are kept as written (`Parameters.cpp:6519-6537`).
#[test]
fn new_document_eol_defaults_to_unix() {
    let read = |attr: &str| {
        let xml = gui(&format!(
            r#"<GUIConfig name="NewDocDefaultSettings" {attr} />"#
        ));
        let config = Config::parse(xml.as_bytes()).expect("parses");
        config
            .value("NewDocDefaultSettings", Some("format"))
            .map(str::to_owned)
    };
    assert_eq!(
        Config::default().value("NewDocDefaultSettings", Some("format")),
        Some("2")
    );
    assert_eq!(read("").as_deref(), Some("2"));
    assert_eq!(read(r#"format="7""#).as_deref(), Some("2"));
    assert_eq!(read(r#"format="0""#).as_deref(), Some("0"));
    assert_eq!(read(r#"format="1""#).as_deref(), Some("1"));
}

/// CFG-DEV-6: snapshots start off in Tessera, so the quit questions of ADR 0015 stay the default;
/// Notepad++'s member starts true (`Parameters.h:870`). A file that says `yes` turns them on, and
/// one without the attribute keeps them off.
#[test]
fn snapshots_start_off() {
    let read = |attr: &str| {
        let xml = gui(&format!(r#"<GUIConfig name="Backup" {attr} />"#));
        let config = Config::parse(xml.as_bytes()).expect("parses");
        config
            .value("Backup", Some("isSnapshotMode"))
            .map(str::to_owned)
    };
    assert_eq!(
        Config::default().value("Backup", Some("isSnapshotMode")),
        Some("no")
    );
    assert_eq!(read("").as_deref(), Some("no"));
    assert_eq!(read(r#"isSnapshotMode="yes""#).as_deref(), Some("yes"));
    assert_eq!(read(r#"isSnapshotMode="no""#).as_deref(), Some("no"));
}
