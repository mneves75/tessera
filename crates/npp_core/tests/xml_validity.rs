//! XML-VALID-1: the settings files Tessera writes, checked the way Notepad++ checks its own
//! (`PowerEditor/Test/xmlValidator/validator_xml.py` at v8.9.9): every file must be well-formed
//! XML, and the two that have a schema there must validate against it, `stylers.xml` and the
//! themes against `theme.xsd`, `langs.xml` against `langs.xsd`. config.xml, session.xml,
//! shortcuts.xml, `.workspace` and UDL files have no schema in xmlValidator, so they get the
//! well-formedness check only; Tessera does not write contextMenu.xml.
//!
//! No XSD validator is in Cargo.lock, so [`Schema`] reads the subset of XSD those two files use
//! (elements in `xs:sequence` with `minOccurs`/`maxOccurs`, attributes with `use`, the types
//! `xs:string`, `xs:integer`, `xs:hexBinary`, `emptyInt` and inline enumerations, `xs:unique`)
//! from the XSD itself at test time, and refuses any construct it does not know. Notepad++'s own
//! model files are validated first, as the control that the reading is not stricter than lxml.
//!
//! The XSDs and model files are read from the clone that `TESSERA_NPP_ORACLE` names; without it
//! the schema half is skipped and the well-formedness half still runs.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use npp_core::formats::config::Config;
use npp_core::formats::langs::LangsFile;
use npp_core::formats::session::SessionFile;
use npp_core::formats::shortcuts::ShortcutsFile;
use npp_core::formats::stylers::StylersFile;
use roxmltree::{Document, Node, ParsingOptions};

const XS: &str = "http://www.w3.org/2001/XMLSchema";

#[derive(Debug, Clone)]
enum Type {
    String,
    Integer,
    HexBinary,
    /// `theme.xsd`'s `emptyInt`: an integer or the empty string.
    EmptyInt,
    Enumeration(Vec<String>),
}

impl Type {
    fn accepts(&self, value: &str) -> bool {
        let integer = |v: &str| {
            let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        };
        // XSD collapses whitespace around these lexical forms.
        let trimmed = value.trim_matches([' ', '\t', '\r', '\n']);
        match self {
            Type::String => true,
            Type::Integer => integer(trimmed),
            Type::HexBinary => {
                trimmed.len().is_multiple_of(2) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
            }
            Type::EmptyInt => trimmed.is_empty() || integer(trimmed),
            Type::Enumeration(values) => values.iter().any(|v| v == trimmed),
        }
    }
}

#[derive(Debug)]
struct Attribute {
    name: String,
    required: bool,
    ty: Type,
}

#[derive(Debug)]
struct Element {
    name: String,
    min: usize,
    max: Option<usize>,
    /// The children's `xs:sequence`, and whether the sequence itself may be absent.
    children: Vec<Element>,
    sequence_optional: bool,
    attributes: Vec<Attribute>,
    /// `xs:simpleContent`: text allowed.
    text: bool,
    /// `xs:unique`: (child element, attribute) pairs whose values must differ.
    unique: Vec<(String, String)>,
}

struct Schema {
    root: Element,
}

fn xs<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|c| {
        c.is_element() && c.tag_name().namespace() == Some(XS) && c.tag_name().name() == name
    })
}

fn xs_all<'a>(node: Node<'a, 'a>, name: &'a str) -> impl Iterator<Item = Node<'a, 'a>> + 'a {
    node.children().filter(move |c| {
        c.is_element() && c.tag_name().namespace() == Some(XS) && c.tag_name().name() == name
    })
}

fn occurs(value: Option<&str>, absent: usize) -> Option<usize> {
    match value {
        None => Some(absent),
        Some("unbounded") => None,
        Some(n) => Some(n.parse().expect("an occurrence count")),
    }
}

impl Schema {
    fn parse(xsd: &str) -> Schema {
        let doc = Document::parse(xsd).expect("the XSD parses");
        let schema = doc.root_element();
        for child in schema.children().filter(Node::is_element) {
            let name = child.tag_name().name();
            assert!(
                matches!(name, "element" | "simpleType"),
                "xs:{name} at the top level is outside the subset"
            );
            if name == "simpleType" {
                assert_eq!(
                    child.attribute("name"),
                    Some("emptyInt"),
                    "unknown named type"
                );
            }
        }
        let root = xs(schema, "element").expect("a root element");
        Schema {
            root: Self::element(root),
        }
    }

    fn element(node: Node<'_, '_>) -> Element {
        for attr in node.attributes() {
            assert!(
                matches!(attr.name(), "name" | "minOccurs" | "maxOccurs"),
                "xs:element/@{} is outside the subset",
                attr.name()
            );
        }
        let mut element = Element {
            name: node.attribute("name").expect("a named element").to_owned(),
            min: occurs(node.attribute("minOccurs"), 1).expect("a finite minOccurs"),
            max: occurs(node.attribute("maxOccurs"), 1),
            children: Vec::new(),
            sequence_optional: false,
            attributes: Vec::new(),
            text: false,
            unique: Vec::new(),
        };
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "complexType" => Self::complex(child, &mut element),
                "unique" => {
                    let selector = xs(child, "selector").and_then(|s| s.attribute("xpath"));
                    let field = xs(child, "field").and_then(|f| f.attribute("xpath"));
                    let field = field.and_then(|f| f.strip_prefix('@'));
                    element.unique.push((
                        selector.expect("a selector").to_owned(),
                        field.expect("an attribute field").to_owned(),
                    ));
                }
                other => panic!("xs:{other} in xs:element is outside the subset"),
            }
        }
        element
    }

    fn complex(node: Node<'_, '_>, element: &mut Element) {
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "sequence" => {
                    for attr in child.attributes() {
                        assert_eq!(attr.name(), "minOccurs", "xs:sequence/@{}", attr.name());
                    }
                    element.sequence_optional = child.attribute("minOccurs") == Some("0");
                    for item in child.children().filter(Node::is_element) {
                        assert_eq!(item.tag_name().name(), "element", "a sequence of elements");
                        element.children.push(Self::element(item));
                    }
                }
                "attribute" => element.attributes.push(Self::attribute(child)),
                "simpleContent" => {
                    element.text = true;
                    let extension = xs(child, "extension").expect("xs:extension");
                    assert_eq!(extension.attribute("base"), Some("xs:string"));
                    for attr in xs_all(extension, "attribute") {
                        element.attributes.push(Self::attribute(attr));
                    }
                }
                other => panic!("xs:{other} in xs:complexType is outside the subset"),
            }
        }
    }

    fn attribute(node: Node<'_, '_>) -> Attribute {
        let ty = match node.attribute("type") {
            Some("xs:string") => Type::String,
            Some("xs:integer") => Type::Integer,
            Some("xs:hexBinary") => Type::HexBinary,
            Some("emptyInt") => Type::EmptyInt,
            Some(other) => panic!("attribute type {other} is outside the subset"),
            None => {
                let restriction = xs(node, "simpleType")
                    .and_then(|s| xs(s, "restriction"))
                    .expect("an inline restriction");
                assert_eq!(restriction.attribute("base"), Some("xs:string"));
                Type::Enumeration(
                    xs_all(restriction, "enumeration")
                        .map(|e| e.attribute("value").expect("a value").to_owned())
                        .collect(),
                )
            }
        };
        Attribute {
            name: node
                .attribute("name")
                .expect("a named attribute")
                .to_owned(),
            required: match node.attribute("use") {
                Some("required") => true,
                Some("optional") | None => false,
                Some(other) => panic!("use={other}"),
            },
            ty,
        }
    }

    /// Every violation in `xml`, or none.
    fn validate(&self, xml: &str) -> Vec<String> {
        let mut errors = Vec::new();
        let options = ParsingOptions {
            allow_dtd: false,
            ..ParsingOptions::default()
        };
        let doc = match Document::parse_with_options(xml, options) {
            Ok(doc) => doc,
            Err(e) => return vec![format!("not well-formed: {e}")],
        };
        let root = doc.root_element();
        if root.tag_name().name() != self.root.name {
            errors.push(format!("root is <{}>", root.tag_name().name()));
        } else {
            check(&self.root, root, &mut errors);
        }
        errors
    }
}

fn check(decl: &Element, node: Node<'_, '_>, errors: &mut Vec<String>) {
    // Only on a violation: `text_pos_at` scans the document from its start.
    let at = || {
        format!(
            "<{}> at {}",
            decl.name,
            node.document().text_pos_at(node.range().start)
        )
    };
    for attr in node.attributes() {
        match decl.attributes.iter().find(|a| a.name == attr.name()) {
            None => errors.push(format!("{}: undeclared attribute {}", at(), attr.name())),
            Some(a) if !a.ty.accepts(attr.value()) => errors.push(format!(
                "{}: {}=\"{}\" is not {:?}",
                at(),
                a.name,
                attr.value(),
                a.ty
            )),
            Some(_) => {}
        }
    }
    for a in decl.attributes.iter().filter(|a| a.required) {
        if node.attribute(a.name.as_str()).is_none() {
            errors.push(format!("{}: missing required attribute {}", at(), a.name));
        }
    }
    if !decl.text {
        let has_text = node
            .children()
            .any(|c| c.is_text() && !c.text().unwrap_or("").trim().is_empty());
        if has_text {
            errors.push(format!("{}: text in element-only content", at()));
        }
    }
    let children: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    if decl.text && !children.is_empty() {
        errors.push(format!("{}: child elements in simple content", at()));
    }
    // The sequence, matched greedily in order.
    let mut index = 0;
    let mut count = 0;
    let skip_mins = decl.sequence_optional && children.is_empty();
    for child in &children {
        let name = child.tag_name().name();
        loop {
            let Some(item) = decl.children.get(index) else {
                errors.push(format!("{}: unexpected <{name}>", at()));
                break;
            };
            if item.name == name {
                count += 1;
                if item.max.is_some_and(|max| count > max) {
                    errors.push(format!("{}: more than {:?} <{name}>", at(), item.max));
                }
                check(item, *child, errors);
                break;
            }
            if count < item.min {
                errors.push(format!("{}: <{}> missing before <{name}>", at(), item.name));
            }
            index += 1;
            count = 0;
        }
        if index >= decl.children.len() {
            break;
        }
    }
    if !skip_mins {
        for (i, item) in decl.children.iter().enumerate().skip(index) {
            let seen = if i == index { count } else { 0 };
            if seen < item.min {
                errors.push(format!("{}: missing <{}>", at(), item.name));
            }
        }
    }
    for (selector, field) in &decl.unique {
        let mut seen = HashSet::new();
        for child in children.iter().filter(|c| c.tag_name().name() == selector) {
            if let Some(value) = child.attribute(field.as_str())
                && !seen.insert(value)
            {
                errors.push(format!(
                    "{}: duplicate {selector}/@{field}=\"{value}\"",
                    at()
                ));
            }
        }
    }
}

fn oracle() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("TESSERA_NPP_ORACLE")?).join("PowerEditor"))
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn utf8(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

fn themes(power_editor: &Path) -> Vec<PathBuf> {
    let mut themes: Vec<PathBuf> = fs::read_dir(power_editor.join("installer/themes"))
        .expect("installer/themes")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "xml"))
        .collect();
    themes.sort();
    themes
}

fn assert_valid(schema: &Schema, name: &str, xml: &str) {
    let errors = schema.validate(xml);
    assert!(
        errors.is_empty(),
        "{name}: {} violations\n{}",
        errors.len(),
        errors[..errors.len().min(20)].join("\n")
    );
}

/// The control: Notepad++'s own model files pass the subset, as they pass lxml in its CI.
#[test]
fn notepad_plus_plus_model_files_validate() {
    let Some(pe) = oracle() else {
        eprintln!(
            "skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone to run the oracle"
        );
        return;
    };
    let xsd = pe.join("Test/xmlValidator");
    let theme = Schema::parse(&utf8(&read(&xsd.join("theme.xsd"))));
    let langs = Schema::parse(&utf8(&read(&xsd.join("langs.xsd"))));
    assert_valid(
        &theme,
        "stylers.model.xml",
        &utf8(&read(&pe.join("src/stylers.model.xml"))),
    );
    assert_valid(
        &langs,
        "langs.model.xml",
        &utf8(&read(&pe.join("src/langs.model.xml"))),
    );
    let themes = themes(&pe);
    assert!(themes.len() >= 20);
    for path in themes {
        assert_valid(&theme, &path.display().to_string(), &utf8(&read(&path)));
    }
}

/// The subset is not vacuous: each kind of violation it reads from the XSD is caught.
#[test]
fn the_schema_subset_catches_violations() {
    let Some(pe) = oracle() else {
        eprintln!(
            "skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone to run the oracle"
        );
        return;
    };
    let theme = Schema::parse(&utf8(&read(&pe.join("Test/xmlValidator/theme.xsd"))));
    let ok = r#"<NotepadPlus><LexerStyles><LexerType name="c" desc="C" ext=""><WordsStyle name="D" styleID="0" fgColor="000000" fontSize="" /></LexerType></LexerStyles><GlobalStyles><WidgetStyle name="G" styleID="0" /></GlobalStyles></NotepadPlus>"#;
    assert!(theme.validate(ok).is_empty(), "{:?}", theme.validate(ok));
    for (bad, why) in [
        (ok.replace(r#" desc="C""#, ""), "missing required attribute desc"),
        (ok.replace(r#"styleID="0" fg"#, r#"styleID="x" fg"#), "is not Integer"),
        (ok.replace("000000", "00000"), "is not HexBinary"),
        (ok.replace(r#"fontSize="""#, r#"fontSize="" extra="1""#), "undeclared attribute extra"),
        (ok.replace("<GlobalStyles>", "<Other/><GlobalStyles>"), "unexpected <Other>"),
        (
            ok.replace("</LexerType>", r#"<WordsStyle name="E" styleID="0" /></LexerType>"#),
            "duplicate WordsStyle/@styleID",
        ),
        (
            ok.replace(r#"<LexerType name="c" desc="C" ext="">"#, r#"<LexerType name="c" desc="C" ext="">x"#),
            "text in element-only content",
        ),
        (
            r#"<NotepadPlus><GlobalStyles><WidgetStyle name="G" styleID="0" /></GlobalStyles></NotepadPlus>"#.to_owned(),
            "<LexerStyles> missing",
        ),
        (ok.replace("<NotepadPlus>", "<NotepadPlus><"), "not well-formed"),
    ] {
        let errors = theme.validate(&bad).join("\n");
        assert!(errors.contains(why), "{why}: got {errors:?} for {bad}");
    }
}

/// `stylers.xml` (the model and every shipped theme as Tessera writes them) and `langs.xml`
/// against Notepad++'s schemas.
#[test]
fn tessera_s_written_stylers_and_langs_validate() {
    let Some(pe) = oracle() else {
        eprintln!(
            "skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone to run the oracle"
        );
        return;
    };
    let xsd = pe.join("Test/xmlValidator");
    let theme = Schema::parse(&utf8(&read(&xsd.join("theme.xsd"))));
    let langs = Schema::parse(&utf8(&read(&xsd.join("langs.xsd"))));
    let mut stylers_files = vec![pe.join("src/stylers.model.xml")];
    stylers_files.extend(themes(&pe));
    for path in stylers_files {
        let file = StylersFile::parse(&read(&path)).expect("Tessera reads it");
        assert_valid(
            &theme,
            &format!("Tessera's {}", path.display()),
            &utf8(&file.to_bytes()),
        );
    }
    let file = LangsFile::parse(&read(&pe.join("src/langs.model.xml"))).expect("Tessera reads it");
    assert_valid(&langs, "Tessera's langs.model.xml", &utf8(&file.to_bytes()));
}

/// The files without a schema: well-formed XML, as `validator_xml.py` requires of every file.
#[test]
fn tessera_s_written_settings_files_are_well_formed() {
    let session = SessionFile::parse(
        br#"<NotepadPlus><Session activeView="0"><mainView activeIndex="0"><File filename="/a &amp; b.txt" lang="C++" encoding="-1"><Mark line="2" /><Fold line="3" /></File></mainView><subView activeIndex="0" /><FileBrowser latestSelectedItem="/src"><root foldername="/src"><expanded path="/src/lib" /></root></FileBrowser></Session></NotepadPlus>"#,
    )
    .expect("a session");
    let project = npp_core::project::parse(
        "<NotepadPlus><Project name=\"A &amp; &quot;B&quot;\"><Folder name=\"src\"><File name=\"x.c\" /></Folder></Project></NotepadPlus>",
        "/w/site.workspace",
    )
    .expect("a workspace");
    let udl_input = read(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/userDefineLangs/markdown._preinstalled.udl.xml"
    )));
    let udl = npp_core::udl::read(&udl_input, 0).expect("a UDL file");
    let written: Vec<(&str, Vec<u8>)> = vec![
        ("config.xml", Config::default().to_bytes()),
        ("session.xml", session.to_bytes().expect("writes")),
        (
            "shortcuts.xml",
            ShortcutsFile::shipped().written().expect("writes"),
        ),
        (
            ".workspace",
            npp_core::project::write(&project, "/w/site.workspace")
                .expect("writes")
                .into_bytes(),
        ),
        ("userDefineLang", npp_core::udl::write(&udl).into_bytes()),
    ];
    for (name, bytes) in written {
        let xml = utf8(&bytes);
        let options = ParsingOptions {
            allow_dtd: false,
            ..ParsingOptions::default()
        };
        if let Err(e) = Document::parse_with_options(&xml, options) {
            panic!("{name} is not well-formed: {e}\n{xml}");
        }
    }
}
