//! M4 ticket 2: `npp_core::lexer_setup` against the goldens `tools/gen_lexer_goldens.py` records
//! from the archived extract (ADR 0017, "The lexer-setup recorder"). The goldens hold every
//! message `defineDocType` sends for the 96 languages of `langs.model.xml`, with the light model,
//! the dark theme and the light model with each style's own keywords.

mod common;

use std::collections::BTreeMap;

use npp_core::formats::langs::{LangType, Langs, LangsFile};
use npp_core::formats::stylers::{Style, Stylers, StylersFile};
use npp_core::lexer_setup::{Call, define_doc_type};

use common::{hex, sha256};

const NPP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/npp");
const GOLDENS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/lexer_goldens");

/// Messages of `defineDocType` that are not the lexer setup: indicators (`:1765-1814`), the fold
/// margin (`showMargin`, `:1835`), tab settings and indentation guides (`:2174-2186`).
const NOT_SETUP: [&str; 7] = [
    "INDICSETFORE",
    "SETMARGINWIDTHN",
    "SETTABWIDTH",
    "SETUSETABS",
    "SETBACKSPACEUNINDENTS",
    "GETINDENTATIONGUIDES",
    "SETINDENTATIONGUIDES",
];

const SETUP: [&str; 10] = [
    "STYLE",
    "STYLECLEARALL",
    "CREATELEXER",
    "SETKEYWORDS",
    "SETPROPERTY",
    "ALLOCATESUBSTYLES",
    "SETIDENTIFIERS",
    "STYLESETEOLFILLED",
    "STYLESETVISIBLE",
    "SETWORDCHARS",
];

fn read(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn langs() -> Langs {
    LangsFile::parse(&read(&format!("{NPP}/langs.model.xml")))
        .expect("langs.model.xml parses")
        .langs
}

fn stylers(bytes: &[u8]) -> Stylers {
    StylersFile::parse(bytes).expect("styles parse").stylers
}

/// `own_keywords` of `tools/gen_lexer_goldens.py`, byte for byte: every `<WordsStyle>` start tag
/// that has a ` keywordClass="` attribute and no text gets the keywords `own_<n>`.
fn own_keywords(styles: &[u8]) -> Vec<u8> {
    const OPEN: &[u8] = b"<WordsStyle";
    const CLOSE: &[u8] = b"</WordsStyle>";
    let mut out = Vec::new();
    let mut at = 0;
    let mut n = 0;
    let mut search = 0;
    while let Some(offset) = styles[search..].windows(OPEN.len()).position(|w| w == OPEN) {
        let start = search + offset;
        let after = start + OPEN.len();
        // The regex's `\b`: the name does not go on.
        if styles
            .get(after)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            search = after;
            continue;
        }
        let Some(gt) = styles[after..].iter().position(|b| *b == b'>') else {
            break;
        };
        let end = after + gt + 1;
        let tag = &styles[start..end];
        out.extend_from_slice(&styles[at..start]);
        at = end;
        search = end;
        let has_class = tag.windows(15).any(|w| w == b" keywordClass=\"");
        let word = format!("own_{n}");
        if has_class && tag.ends_with(b"/>") {
            let body = &tag[..tag.len() - 2];
            let trimmed = body.len()
                - body
                    .iter()
                    .rev()
                    .take_while(|b| b.is_ascii_whitespace())
                    .count();
            out.extend_from_slice(&body[..trimmed]);
            out.push(b'>');
            out.extend_from_slice(word.as_bytes());
            out.extend_from_slice(CLOSE);
            n += 1;
        } else if has_class && styles[end..].starts_with(CLOSE) {
            out.extend_from_slice(tag);
            out.extend_from_slice(word.as_bytes());
            n += 1;
        } else {
            out.extend_from_slice(tag);
        }
    }
    out.extend_from_slice(&styles[at..]);
    out
}

fn digest(text: &str) -> String {
    format!("{} {}", text.len(), &hex(&sha256(text.as_bytes()))[..16])
}

/// The recorder's escapes for a string argument (recorder.cpp, `escaped`).
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

/// The messages the extract's `setSpecialStyle` sends for `style`
/// (`tools/gen_lexer_goldens/oracle/editview/ScintillaEditView.cpp:295-328`), with its two marked
/// changes: Courier New becomes Menlo (every other face counts as installed, the recorder sets no
/// font callback), and a size is ×96/72, rounded (`std::lround`).
fn style_items(style: &Style) -> (String, Vec<String>) {
    // `execute(..., styleID, ...)`: an int widened to WPARAM.
    let id = (i64::from(style.id) as u64).to_string();
    let mut items = Vec::new();
    if style.colour_style & 1 != 0 {
        items.push(format!("fore={:06X}", style.fg.0 & 0xFF_FFFF));
    }
    if style.colour_style & 2 != 0 {
        items.push(format!("back={:06X}", style.bg.0 & 0xFF_FFFF));
    }
    if let Some(face) = style.font_name.as_deref().filter(|f| !f.is_empty()) {
        let face = if face == "Courier New" { "Menlo" } else { face };
        items.push(format!("font={}", escaped(face)));
    }
    if style.font_style != -1 {
        items.push(format!("bold={}", style.font_style & 1));
        items.push(format!("italic={}", style.font_style & 2));
        items.push(format!("underline={}", style.font_style & 4));
    }
    if style.font_size > 0 {
        let size = (f64::from(style.font_size) * 96.0 / 72.0).round() as i64;
        items.push(format!("size={size}"));
    }
    (id, items)
}

/// The golden lines for `calls`. `answers` are the lexer's answers to `SCI_ALLOCATESUBSTYLES`, in
/// order, as the golden recorded them.
fn render(calls: &[Call], answers: &mut impl Iterator<Item = i64>) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    // The style a `STYLE` line being built is for, as `compact` in gen_lexer_goldens.py groups a
    // run of setters on one style.
    let mut open: Option<String> = None;
    for call in calls {
        if let Call::Style(style) = call {
            let (id, items) = style_items(style);
            for item in items {
                match (&open, lines.last_mut()) {
                    (Some(current), Some(last)) if *current == id => {
                        last.push('\t');
                        last.push_str(&item);
                    }
                    _ => {
                        lines.push(format!("STYLE {id}\t{item}"));
                        open = Some(id.clone());
                    }
                }
            }
            continue;
        }
        open = None;
        match call {
            Call::Style(_) => {}
            Call::ClearAll => lines.push("STYLECLEARALL 0 0".to_owned()),
            Call::Lexer(name) => lines.push(format!("CREATELEXER {name}")),
            Call::Keywords { set, words } => lines.push(match words {
                Some(words) => format!("SETKEYWORDS {set} {}", digest(words)),
                None => format!("SETKEYWORDS {set} null"),
            }),
            Call::Property { key, value } => lines.push(format!("SETPROPERTY {key}\t{value}")),
            Call::SubStyles { base, identifiers } => {
                let first = answers
                    .next()
                    .expect("the golden allocates as many substyle sets");
                lines.push(format!(
                    "ALLOCATESUBSTYLES {base} {} -> {first}",
                    identifiers.len()
                ));
                // populateSubStyleKeywords (:802-816): the answer's low byte, then one style each.
                let first = first & 0xFF;
                for (i, words) in identifiers.iter().enumerate() {
                    lines.push(format!(
                        "SETIDENTIFIERS {} {}",
                        first + i as i64,
                        digest(words)
                    ));
                }
            }
            Call::EolFilled(style) => lines.push(format!("STYLESETEOLFILLED {style} 1")),
            Call::Visible { style, visible } => {
                lines.push(format!("STYLESETVISIBLE {style} {}", u8::from(*visible)));
            }
            Call::WordChars(chars) => lines.push(format!("SETWORDCHARS 0\t{}", escaped(chars))),
        }
    }
    lines
}

struct Section {
    name: String,
    lexer: String,
    setup: Vec<String>,
}

/// A golden file's `[light]`, `[dark]` and `[own]` sections, keeping the setup messages. Every
/// other message must be one `NOT_SETUP` names.
fn sections(file: &str, text: &str) -> BTreeMap<String, Section> {
    let mut out = BTreeMap::new();
    let mut current: Option<(String, Section)> = None;
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if let Some((key, section)) = current.take() {
                out.insert(key, section);
            }
            current = Some((
                name.to_owned(),
                Section {
                    name: String::new(),
                    lexer: String::new(),
                    setup: Vec::new(),
                },
            ));
            continue;
        }
        let (_, section) = current.as_mut().expect("a line inside a section");
        if let Some(header) = line.strip_prefix("== ") {
            let (name, lexer) = header.split_once(' ').expect("`== <name> <lexer>`");
            section.name = name.to_owned();
            section.lexer = lexer.to_owned();
            continue;
        }
        let head = line.split([' ', '\t']).next().unwrap_or("");
        if SETUP.contains(&head) {
            section.setup.push(line.to_owned());
        } else {
            assert!(
                NOT_SETUP.contains(&head),
                "{file}: `{line}` is neither setup nor a listed other message"
            );
        }
    }
    if let Some((key, section)) = current {
        out.insert(key, section);
    }
    out
}

#[test]
fn goldens_match_sha256sums() {
    let list = String::from_utf8(read(&format!("{GOLDENS}/SHA256SUMS"))).expect("UTF-8");
    let mut listed = 0;
    for line in list.lines() {
        let (hash, name) = line.split_once("  ").expect("`<hash>  <name>`");
        assert_eq!(
            hex(&sha256(&read(&format!("{GOLDENS}/{name}")))),
            hash,
            "{name}"
        );
        listed += 1;
    }
    let files = std::fs::read_dir(GOLDENS)
        .expect("goldens folder")
        .filter(|e| {
            e.as_ref()
                .is_ok_and(|e| e.path().extension().is_some_and(|x| x == "txt"))
        })
        .count();
    assert_eq!((listed, files), (96, 96));
}

#[test]
fn lexer_setup_matches_extract_goldens() {
    let langs = langs();
    let model = read(&format!("{NPP}/stylers.model.xml"));
    let styles = [
        ("light", stylers(&model)),
        (
            "dark",
            stylers(&read(&format!("{NPP}/themes/DarkModeDefault.xml"))),
        ),
        ("own", stylers(&own_keywords(&model))),
    ];
    assert_eq!(langs.languages.len(), 96);
    let mut failures = Vec::new();
    for language in &langs.languages {
        let file = format!("{}.txt", language.name);
        let text = String::from_utf8(read(&format!("{GOLDENS}/{file}"))).expect("UTF-8");
        let sections = sections(&file, &text);
        let lang = LangType::from_lang_name(&language.name);
        assert_eq!(lang.lang_name(), language.name, "{file}: the name resolves");
        for (key, stylers) in &styles {
            let section = sections
                .get(*key)
                .unwrap_or_else(|| panic!("{file}: [{key}]"));
            assert_eq!(
                (section.name.as_str(), section.lexer.as_str()),
                (language.name.as_str(), lang.lexer_id()),
                "{file} [{key}]"
            );
            let mut answers = section.setup.iter().filter_map(|line| {
                line.strip_prefix("ALLOCATESUBSTYLES ")
                    .and_then(|rest| rest.rsplit_once(" -> "))
                    .map(|(_, first)| first.parse::<i64>().expect("an answer"))
            });
            let actual = render(
                &define_doc_type(lang, &langs, stylers, None, Default::default()),
                &mut answers,
            );
            if actual != section.setup {
                let at = actual
                    .iter()
                    .zip(&section.setup)
                    .position(|(a, e)| a != e)
                    .unwrap_or(actual.len().min(section.setup.len()));
                failures.push(format!(
                    "{file} [{key}] line {at}: got {:?}, golden {:?}",
                    actual.get(at),
                    section.setup.get(at)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of 288 sections differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The own-keywords variant reaches every keyword class the model names (a mix-up of slots in a
/// setter shows as a digest mismatch only if the marker is there).
#[test]
fn own_keywords_variant_marks_every_classed_style() {
    let model = read(&format!("{NPP}/stylers.model.xml"));
    let plain = stylers(&model);
    let own = stylers(&own_keywords(&model));
    let mut marked = 0;
    for (lexer, own_lexer) in plain.lexers.iter().zip(&own.lexers) {
        for (style, own_style) in lexer.styles.iter().zip(&own_lexer.styles) {
            // A style that ships its own keywords (html's USER ATTRIBUTES1 has "download") keeps them.
            if style.keyword_class.is_some() && style.keywords.is_empty() {
                assert!(
                    own_style.keywords.starts_with("own_"),
                    "{} {}",
                    lexer.name,
                    style.name
                );
                marked += 1;
            } else {
                assert_eq!(own_style.keywords, style.keywords);
            }
        }
    }
    assert!(marked > 300, "{marked}");
    assert!(
        plain
            .lexers
            .iter()
            .flat_map(|l| &l.styles)
            .any(|s| s.keyword_class.is_some() && !s.keywords.is_empty()),
        "the model ships a style with its own keywords"
    );
}
