//! User-defined languages: `userDefineLang.xml` and `userDefineLangs/*.xml`, read and written as
//! Notepad++ v8.9.9 does (docs/spec/02-formats/udl.md). Cited lines are `Parameters.cpp` unless
//! another file is named.

use crate::api::{MAX_DEPTH, MAX_FILE_BYTES, child, decode, nesting};

pub mod fields;

/// `NB_MAX_USER_LANG` (`NppConstants.h:338`): languages read across every file.
pub const MAX_USER_LANGS: usize = 30;
/// `max_char` (`NppConstants.h:360`): a list this long or longer is replaced by [`LIST_TOO_LONG`].
pub const MAX_LIST_BYTES: usize = 30 * 1024;
pub const LIST_TOO_LONG: &str = "imported string too long, needs to be < max_char(30720)";
/// `SCE_USER_KWLIST_TOTAL`, `SCE_USER_STYLE_TOTAL_STYLES`, `SCE_USER_TOTAL_KEYWORD_GROUPS`
/// (`SciLexer.h:2424-2455`).
pub const LISTS: usize = 28;
pub const STYLES: usize = 24;
pub const KEYWORD_GROUPS: usize = 8;
/// `SCE_UDL_VERSION_MAJOR.MINOR` (`SciLexer.h:2391-2392`), the version every write states.
pub const UDL_VERSION: &str = "2.1";
/// A colour the file did not give: `STYLE_NOT_USED` as a `COLORREF` (`NppConstants.h:310`).
pub const NOT_USED: u32 = 0xFFFF_FFFF;
const BLACK: u32 = 0;
const WHITE: u32 = 0xFF_FFFF;

/// The list names the writer uses, by `SCE_USER_KWLIST_*` index: the last name
/// `GlobalMappers` (`UserDefineDialog.h:63-121`) gives each index.
pub const LIST_NAMES: [&str; LISTS] = [
    "Comments",
    "Numbers, prefix1",
    "Numbers, prefix2",
    "Numbers, extras1",
    "Numbers, extras2",
    "Numbers, suffix1",
    "Numbers, suffix2",
    "Numbers, range",
    "Operators1",
    "Operators2",
    "Folders in code1, open",
    "Folders in code1, middle",
    "Folders in code1, close",
    "Folders in code2, open",
    "Folders in code2, middle",
    "Folders in code2, close",
    "Folders in comment, open",
    "Folders in comment, middle",
    "Folders in comment, close",
    "Keywords1",
    "Keywords2",
    "Keywords3",
    "Keywords4",
    "Keywords5",
    "Keywords6",
    "Keywords7",
    "Keywords8",
    "Delimiters",
];

/// Older names the reader also accepts (`UserDefineDialog.h:63-69`, `:79-82`).
const OLD_LIST_NAMES: [(&str, usize); 11] = [
    ("Operators", 8),
    ("Folder+", 10),
    ("Folder-", 12),
    ("Words1", 19),
    ("Words2", 20),
    ("Words3", 21),
    ("Words4", 22),
    ("Numbers, additional", 7),
    ("Numbers, prefixes", 2),
    ("Numbers, extras with prefixes", 4),
    ("Numbers, suffixes", 6),
];

/// The style names, by `SCE_USER_STYLE_*` id (`UserDefineDialog.h:147-170`).
pub const STYLE_NAMES: [&str; STYLES] = [
    "DEFAULT",
    "COMMENTS",
    "LINE COMMENTS",
    "NUMBERS",
    "KEYWORDS1",
    "KEYWORDS2",
    "KEYWORDS3",
    "KEYWORDS4",
    "KEYWORDS5",
    "KEYWORDS6",
    "KEYWORDS7",
    "KEYWORDS8",
    "OPERATORS",
    "FOLDER IN CODE1",
    "FOLDER IN CODE2",
    "FOLDER IN COMMENT",
    "DELIMITERS1",
    "DELIMITERS2",
    "DELIMITERS3",
    "DELIMITERS4",
    "DELIMITERS5",
    "DELIMITERS6",
    "DELIMITERS7",
    "DELIMITERS8",
];

/// Older style names the reader also accepts (`UserDefineDialog.h:126-138`).
const OLD_STYLE_NAMES: [(&str, u8); 13] = [
    ("FOLDEROPEN", 13),
    ("FOLDERCLOSE", 13),
    ("KEYWORD1", 4),
    ("KEYWORD2", 5),
    ("KEYWORD3", 6),
    ("KEYWORD4", 7),
    ("COMMENT", 1),
    ("COMMENT LINE", 2),
    ("NUMBER", 3),
    ("OPERATOR", 12),
    ("DELIMINER1", 16),
    ("DELIMINER2", 17),
    ("DELIMINER3", 18),
];

/// One UDL file: the top-level nodes Notepad++ keeps around `<NotepadPlus>`, and its languages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdlFile {
    pub kept: Vec<Kept>,
    pub langs: Vec<UserLang>,
}

/// A top-level node outside `<NotepadPlus>`, which a write keeps in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// `<?xml …?>` and its pseudo-attributes.
    Declaration(Vec<(String, String)>),
    Comment(String),
    /// Another top-level element, as its source text with LF line ends.
    Element(String),
}

/// `UserLangContainer` (`Parameters.h:1032-1130`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserLang {
    pub name: String,
    pub ext: String,
    pub udl_version: String,
    pub dark_mode_theme: bool,
    pub case_ignored: bool,
    pub allow_fold_of_comments: bool,
    pub fold_compact: bool,
    pub force_pure_lc: i32,
    pub decimal_separator: i32,
    /// `Keywords1`–`Keywords8` match as prefixes.
    pub prefix: [bool; KEYWORD_GROUPS],
    /// The lists as stored, still encoded, by `SCE_USER_KWLIST_*` index.
    pub lists: [String; LISTS],
    /// In the order read, then the ids the file lacked in id order.
    pub styles: Vec<Style>,
    /// `_isUnset` (`Parameters.h:1125`): never loaded from a file, so the first Styler starts its
    /// styles at the theme (`startAtTheme`, `Parameters.cpp:9573-9595`). In memory only; never
    /// written.
    pub unset: bool,
}

/// A `WordsStyle` (`Parameters.h:334-353`). Colours are `0xRRGGBB` with the high byte `strtol`
/// left, so an unreadable one is [`NOT_USED`]; the name is `STYLE_NAMES[id]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    pub id: u8,
    pub fg: u32,
    pub bg: u32,
    pub color_style: i32,
    /// Empty when the file gave none or an empty one; the writer omits both.
    pub font_name: String,
    pub font_style: i32,
    pub font_size: i32,
    /// `SCE_USER_MASK_NESTING_*` bits (`SciLexer.h:2458-2485`).
    pub nesting: i32,
}

impl Style {
    /// A style the file lacked (`Parameters.h:383-390`, filled at `:4394-4400`).
    fn unset(id: u8) -> Self {
        Style {
            id,
            fg: BLACK,
            bg: WHITE,
            color_style: 3,
            font_name: String::new(),
            font_style: -1,
            font_size: -1,
            nesting: 0,
        }
    }
}

impl UserLang {
    /// The container the UDL dialog edits before it is named (`UserLangContainer()`,
    /// `Parameters.h:1035`, `_pCurrentUserLang`): no extension, every flag off, every list empty
    /// and every style unset, named `name`.
    pub fn new(name: &str) -> Self {
        UserLang {
            name: name.to_owned(),
            ext: String::new(),
            udl_version: String::new(),
            dark_mode_theme: false,
            case_ignored: false,
            allow_fold_of_comments: false,
            fold_compact: false,
            force_pure_lc: 0,
            decimal_separator: 0,
            prefix: [false; KEYWORD_GROUPS],
            lists: std::array::from_fn(|_| String::new()),
            styles: (0..STYLES as u8).map(Style::unset).collect(),
            unset: true,
        }
    }
}

impl UdlFile {
    /// The document `writeDefaultUDL` starts when `userDefineLang.xml` did not load (`:4625-4630`).
    pub fn new() -> Self {
        UdlFile {
            kept: vec![Kept::Declaration(vec![
                ("version".into(), "1.0".into()),
                ("encoding".into(), "UTF-8".into()),
            ])],
            langs: Vec::new(),
        }
    }
}

impl Default for UdlFile {
    fn default() -> Self {
        Self::new()
    }
}

/// Reads a UDL file when `loaded` languages are already read from earlier files. `None` is a file
/// Notepad++ does not use: unreadable XML or no `<NotepadPlus>` (`:2896-2906`, `:1579-1615`).
/// Tessera also refuses one over [`MAX_FILE_BYTES`] or nested deeper than [`MAX_DEPTH`]. A file
/// that yields no language is still `Some`; Notepad++ forgets it (`:1589-1597`).
pub fn read(bytes: &[u8], loaded: usize) -> Option<UdlFile> {
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    let text = decode(bytes);
    if nesting(&text)? > MAX_DEPTH {
        return None;
    }
    // pugixml accepts several top-level elements and drops text between them
    // (`pugixml.cpp:3535`); roxmltree wants one root, so the body after the declaration is read
    // inside a wrapper element.
    let (declaration, body) = declaration(&text);
    crate::formats::xml::check_bounds(body, MAX_DEPTH).ok()?;
    let wrapped = format!("<w>{body}</w>");
    let doc = roxmltree::Document::parse(&wrapped).ok()?;
    let top = doc.root_element();
    let root = child(top, "NotepadPlus")?;

    let mut kept = Vec::new();
    if let Some(declaration) = declaration {
        kept.push(Kept::Declaration(utf8_declaration(declaration)));
    }
    // Comment text keeps its CRs in roxmltree as in pugixml without `parse_eol`; the writer
    // normalises it (`NppXml.h:107-125`), so the model holds it normalised.
    for node in top.children().filter(|n| n.id() != root.id()) {
        if node.is_comment() {
            kept.push(Kept::Comment(normalize_eol(
                node.text().unwrap_or_default(),
            )));
        } else if node.is_element() {
            kept.push(Kept::Element(normalize_eol(&wrapped[node.range()])));
        }
    }

    // `feedUserLang` (`:4352-4412`).
    let mut langs = Vec::new();
    for node in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("UserLang"))
    {
        if loaded + langs.len() >= MAX_USER_LANGS {
            break;
        }
        let name = node.attribute("name").unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        if let Some(lang) = user_lang(node, name) {
            langs.push(lang);
        }
    }
    Some(UdlFile { kept, langs })
}

/// One `<UserLang>`, or `None` when `Settings`, `KeywordLists` or `Styles` is missing.
fn user_lang(node: roxmltree::Node, name: &str) -> Option<UserLang> {
    let version = node.attribute("udlVersion").unwrap_or_default();
    let mut lang = UserLang {
        name: name.to_owned(),
        ext: node.attribute("ext").unwrap_or_default().to_owned(),
        udl_version: version.to_owned(),
        dark_mode_theme: flag(node, "darkModeTheme"),
        case_ignored: false,
        allow_fold_of_comments: false,
        fold_compact: false,
        force_pure_lc: 0,
        decimal_separator: 0,
        prefix: [false; KEYWORD_GROUPS],
        lists: Default::default(),
        styles: Vec::new(),
        // Loaded from a file (`feedUserLang`, `:4402`).
        unset: false,
    };

    // `feedUserSettings` (`:5141-5175`).
    let settings = child(node, "Settings")?;
    if let Some(global) = child(settings, "Global") {
        lang.case_ignored = flag(global, "caseIgnored");
        lang.allow_fold_of_comments = flag(global, "allowFoldOfComments");
        lang.force_pure_lc = int(global, "forcePureLC", 0);
        lang.decimal_separator = int(global, "decimalSeparator", 0);
        lang.fold_compact = flag(global, "foldCompact");
    }
    if let Some(prefix) = child(settings, "Prefix") {
        if version == "2.1" || version == "2.0" {
            for (i, on) in lang.prefix.iter_mut().enumerate() {
                *on = flag(prefix, LIST_NAMES[19 + i]);
            }
        } else {
            for (i, on) in lang.prefix.iter_mut().take(4).enumerate() {
                *on = flag(prefix, &format!("words{}", i + 1));
            }
        }
    }

    // `feedUserKeywordList` (`:5178-5256`).
    for list in child(node, "KeywordLists")?
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("Keywords"))
    {
        let list_name = list.attribute("name").unwrap_or_default();
        let Some(value) = first_value(list) else {
            continue;
        };
        if version.is_empty() && list_name == "Delimiters" {
            lang.lists[27] = old_delimiters(&value);
        } else if list_name == "Comment" {
            lang.lists[0] = old_comments(&value);
        } else if let Some(id) = list_id(list_name) {
            lang.lists[id] = if value.len() < MAX_LIST_BYTES {
                value
            } else {
                LIST_TOO_LONG.to_owned()
            };
        }
    }

    // `feedUserStyles` (`:5258-5273`) through `StyleArray::addStyler` (`:5463-5525`).
    for style in child(node, "Styles")?
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("WordsStyle"))
    {
        let Some(id) = style_id(style.attribute("name").unwrap_or_default()) else {
            continue;
        };
        if lang.styles.iter().any(|s| s.id == id) {
            continue;
        }
        let colour = |name| style.attribute(name).map_or(NOT_USED, |v| hex(v) as u32);
        lang.styles.push(Style {
            id,
            fg: colour("fgColor"),
            bg: colour("bgColor"),
            color_style: int(style, "colorStyle", 3),
            font_name: style.attribute("fontName").unwrap_or_default().to_owned(),
            font_style: int(style, "fontStyle", -1),
            font_size: int(style, "fontSize", -1),
            nesting: int(style, "nesting", 0),
        });
    }
    for id in 0..STYLES as u8 {
        if !lang.styles.iter().any(|s| s.id == id) {
            lang.styles.push(Style::unset(id));
        }
    }
    Some(lang)
}

fn list_id(name: &str) -> Option<usize> {
    LIST_NAMES.iter().position(|&n| n == name).or_else(|| {
        OLD_LIST_NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|&(_, id)| id)
    })
}

fn style_id(name: &str) -> Option<u8> {
    STYLE_NAMES
        .iter()
        .position(|&n| n == name)
        .map(|id| id as u8)
        .or_else(|| {
            OLD_STYLE_NAMES
                .iter()
                .find(|(n, _)| *n == name)
                .map(|&(_, id)| id)
        })
}

/// The value of the first child pugixml keeps under `parse_cdata | parse_escapes |
/// parse_comments` (`NppXml.h:101-105`): an element gives `""`, a comment its text. Text whose
/// source is only spaces, tabs and line ends is not a node; pugixml tests the characters as
/// written, before `&#32;` and the like are decoded (`pugixml.cpp:3513-3531`), and whitespace-only
/// CDATA stays a node (`:3172-3181`).
fn first_value(node: roxmltree::Node) -> Option<String> {
    node.children().find_map(|n| match n.node_type() {
        roxmltree::NodeType::Element => Some(String::new()),
        roxmltree::NodeType::Comment => Some(n.text().unwrap_or_default().to_owned()),
        roxmltree::NodeType::Text => {
            let source = &n.document().input_text()[n.range()];
            (!source
                .bytes()
                .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')))
            .then(|| n.text().unwrap_or_default().to_owned())
        }
        _ => None,
    })
}

/// The pre-2.0 `Delimiters` value, six characters with `0` for none (`:5191-5205`). Notepad++
/// reads past a shorter value; Tessera takes a missing character as `0`.
fn old_delimiters(value: &str) -> String {
    let bytes = value.as_bytes();
    let at = |i: usize| bytes.get(i).copied().unwrap_or(b'0');
    let mut out = Vec::new();
    let mut slot = |text: &[u8], i: Option<usize>| {
        out.extend_from_slice(text);
        if let Some(i) = i
            && at(i) != b'0'
        {
            out.push(at(i));
        }
    };
    slot(b"00", Some(0));
    slot(b" 01", None);
    slot(b" 02", Some(3));
    slot(b" 03", Some(1));
    slot(b" 04", None);
    slot(b" 05", Some(4));
    slot(b" 06", Some(2));
    slot(b" 07", None);
    slot(b" 08", Some(5));
    slot(b" 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23", None);
    String::from_utf8_lossy(&out).into_owned()
}

/// The pre-2.0 `Comment` list (`:5206-5237`). Its loops replace every `" 0"`, `" 1"` and
/// `" 2"`; none of those can overlap or be made by a replacement, so `replace` is the same.
fn old_comments(value: &str) -> String {
    let text = format!(" {value}")
        .replace(" 0", " 00")
        .replace(" 1", " 03")
        .replace(" 2", " 04")
        + " 01 02";
    text[1..].to_owned()
}

/// `getBoolAttribute` (`:719-730`): `yes` or `no`, anything else the default `false`.
fn flag(node: roxmltree::Node, name: &str) -> bool {
    node.attribute(name) == Some("yes")
}

/// pugixml's `as_int` (`pugixml.cpp:4624-4709`): a missing attribute is the default; otherwise
/// leading spaces, a sign, `0x` for hex, then digits up to the first other character, clamped to
/// `i32`. No digits is 0.
fn int(node: roxmltree::Node, name: &str, default: i32) -> i32 {
    let Some(value) = node.attribute(name) else {
        return default;
    };
    let s = value.trim_start_matches([' ', '\t', '\r', '\n']).as_bytes();
    let negative = s.first() == Some(&b'-');
    let s = if matches!(s.first(), Some(b'-' | b'+')) {
        &s[1..]
    } else {
        s
    };
    let (s, radix) = if s.len() >= 2 && s[0] == b'0' && (s[1] | b' ') == b'x' {
        (&s[2..], 16)
    } else {
        (s, 10)
    };
    let magnitude = s
        .iter()
        .map_while(|&b| char::from(b).to_digit(radix))
        .fold(0_u64, |acc, d| {
            acc.saturating_mul(u64::from(radix))
                .saturating_add(u64::from(d))
        });
    if negative {
        i32::try_from(-i64::try_from(magnitude).unwrap_or(i64::MAX)).unwrap_or(i32::MIN)
    } else {
        i32::try_from(magnitude).unwrap_or(i32::MAX)
    }
}

/// `hexStrVal` (`:658-673`): `strtol` in base 16 on Windows' 32-bit `long`. Empty is 0; no
/// digits or anything after them is -1; out of range is `LONG_MAX` or `LONG_MIN`.
fn hex(value: &str) -> i32 {
    if value.is_empty() {
        return 0;
    }
    let s = value
        .trim_start_matches([' ', '\t', '\n', '\u{b}', '\u{c}', '\r'])
        .as_bytes();
    let negative = s.first() == Some(&b'-');
    let mut s = if matches!(s.first(), Some(b'-' | b'+')) {
        &s[1..]
    } else {
        s
    };
    if s.len() >= 3 && s[0] == b'0' && (s[1] | b' ') == b'x' && s[2].is_ascii_hexdigit() {
        s = &s[2..];
    }
    let digits = s.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if digits == 0 || digits != s.len() {
        return -1;
    }
    let magnitude = s.iter().fold(0_u64, |acc, &b| {
        acc.saturating_mul(16)
            .saturating_add(u64::from(char::from(b).to_digit(16).unwrap_or(0)))
    });
    if negative {
        i32::try_from(-i64::try_from(magnitude).unwrap_or(i64::MAX)).unwrap_or(i32::MIN)
    } else {
        i32::try_from(magnitude).unwrap_or(i32::MAX)
    }
}

/// The pseudo-attributes of a leading `<?xml …?>`, which roxmltree reads but does not keep, and
/// the text after it. Without a readable declaration the whole text is the body.
fn declaration(text: &str) -> (Option<Vec<(String, String)>>, &str) {
    let parsed = || {
        let rest = text.strip_prefix("<?xml")?;
        if !rest.starts_with([' ', '\t', '\r', '\n']) {
            return None;
        }
        let end = rest.find("?>")?;
        let element = format!("<d{}/>", &rest[..end]);
        crate::formats::xml::check_bounds(&element, MAX_DEPTH).ok()?;
        let doc = roxmltree::Document::parse(&element).ok()?;
        let attributes = doc
            .root_element()
            .attributes()
            .map(|a| (a.name().to_owned(), a.value().to_owned()))
            .collect();
        Some((attributes, &rest[end + 2..]))
    };
    match parsed() {
        Some((attributes, body)) => (Some(attributes), body),
        None => (None, text),
    }
}

/// Tessera's deviation: the bytes written are UTF-8 (`save_file` defaults to `encoding_auto`,
/// `pugixml.hpp:1201`, `pugixml.cpp:3675-3687`), and Notepad++ keeps a declaration naming another
/// encoding (`pugixml.cpp:7921-7929`), so its next read is mojibake. Tessera declares UTF-8.
fn utf8_declaration(mut attributes: Vec<(String, String)>) -> Vec<(String, String)> {
    for (name, value) in &mut attributes {
        if name == "encoding" && !value.eq_ignore_ascii_case("UTF-8") {
            *value = "UTF-8".to_owned();
        }
    }
    attributes
}

/// Writes a UDL file as `writeDefaultUDL`/`writeNonDefaultUDL` (`:4619-4712`) do: the kept
/// top-level nodes in order, then a new `<NotepadPlus>` built by `insertUserLang2Tree`
/// (`:9046-9142`), laid out as pugixml's `format_indent` with four spaces and saved in Windows
/// text mode, so every line ends in CRLF (`NppXml.h:107-125`, `pugixml.cpp:4145-4450`).
pub fn write(file: &UdlFile) -> String {
    let mut out = String::new();
    for node in &file.kept {
        match node {
            Kept::Declaration(attributes) => {
                out.push_str("<?xml");
                for (name, value) in &utf8_declaration(attributes.clone()) {
                    out.push_str(&format!(" {name}=\"{}\"", escape_attribute(value)));
                }
                out.push_str("?>\n");
            }
            Kept::Element(source) => {
                out.push_str(source);
                out.push('\n');
            }
            Kept::Comment(text) => {
                out.push_str("<!--");
                let text = normalize_eol(text);
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    out.push(c);
                    if c == '-' && matches!(chars.peek(), Some('-') | None) {
                        out.push(' ');
                    }
                }
                out.push_str("-->\n");
            }
        }
    }
    if file.langs.is_empty() {
        out.push_str("<NotepadPlus />\n");
    } else {
        out.push_str("<NotepadPlus>\n");
        for lang in &file.langs {
            write_lang(&mut out, lang);
        }
        out.push_str("</NotepadPlus>\n");
    }
    out.replace('\n', "\r\n")
}

fn write_lang(out: &mut String, lang: &UserLang) {
    let yes_no = |on: bool| if on { "yes" } else { "no" }.to_owned();
    let mut attributes = vec![("name", lang.name.clone()), ("ext", lang.ext.clone())];
    if lang.dark_mode_theme {
        attributes.push(("darkModeTheme", "yes".into()));
    }
    attributes.push(("udlVersion", UDL_VERSION.into()));
    open(out, 1, "UserLang", &attributes);

    open(out, 2, "Settings", &[]);
    empty(
        out,
        3,
        "Global",
        &[
            ("caseIgnored", yes_no(lang.case_ignored)),
            ("allowFoldOfComments", yes_no(lang.allow_fold_of_comments)),
            ("foldCompact", yes_no(lang.fold_compact)),
            ("forcePureLC", lang.force_pure_lc.to_string()),
            ("decimalSeparator", lang.decimal_separator.to_string()),
        ],
    );
    let prefix: Vec<_> = (0..KEYWORD_GROUPS)
        .map(|i| (LIST_NAMES[19 + i], yes_no(lang.prefix[i])))
        .collect();
    empty(out, 3, "Prefix", &prefix);
    close(out, 2, "Settings");

    open(out, 2, "KeywordLists", &[]);
    for (name, list) in LIST_NAMES.iter().zip(&lang.lists) {
        let attributes = [("name", (*name).to_owned())];
        if list.is_empty() {
            empty(out, 3, "Keywords", &attributes);
        } else {
            start(out, 3, "Keywords", &attributes);
            out.push('>');
            out.push_str(&escape_text(&normalize_eol(list)));
            out.push_str("</Keywords>\n");
        }
    }
    close(out, 2, "KeywordLists");

    if lang.styles.is_empty() {
        empty(out, 2, "Styles", &[]);
    } else {
        open(out, 2, "Styles", &[]);
        for style in &lang.styles {
            let name = STYLE_NAMES
                .get(usize::from(style.id))
                .copied()
                .unwrap_or("");
            let mut attributes = vec![
                ("name", name.to_owned()),
                ("fgColor", format!("{:06X}", style.fg & WHITE)),
                ("bgColor", format!("{:06X}", style.bg & WHITE)),
            ];
            if style.color_style != 3 {
                attributes.push(("colorStyle", style.color_style.to_string()));
            }
            if !style.font_name.is_empty() {
                attributes.push(("fontName", style.font_name.clone()));
            }
            let font_style = if style.font_style == -1 {
                0
            } else {
                style.font_style
            };
            attributes.push(("fontStyle", font_style.to_string()));
            if style.font_size != -1 {
                let size = if style.font_size == 0 {
                    String::new()
                } else {
                    style.font_size.to_string()
                };
                attributes.push(("fontSize", size));
            }
            attributes.push(("nesting", style.nesting.to_string()));
            empty(out, 3, "WordsStyle", &attributes);
        }
        close(out, 2, "Styles");
    }
    close(out, 1, "UserLang");
}

fn start(out: &mut String, depth: usize, name: &str, attributes: &[(&str, String)]) {
    out.push_str(&"    ".repeat(depth));
    out.push('<');
    out.push_str(name);
    for (key, value) in attributes {
        out.push_str(&format!(" {key}=\"{}\"", escape_attribute(value)));
    }
}

fn open(out: &mut String, depth: usize, name: &str, attributes: &[(&str, String)]) {
    start(out, depth, name, attributes);
    out.push_str(">\n");
}

fn empty(out: &mut String, depth: usize, name: &str, attributes: &[(&str, String)]) {
    start(out, depth, name, attributes);
    out.push_str(" />\n");
}

fn close(out: &mut String, depth: usize, name: &str) {
    out.push_str(&format!("{}</{name}>\n", "    ".repeat(depth)));
}

/// `normalizeEOL` (`NppXml.h:283-308`), which `saveFileUDL` runs on every text and comment.
fn normalize_eol(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// pugixml's `text_output_escaped` for text (`pugixml.cpp:4018-4073`, table at `:1955-1972`):
/// `&`, `<`, `>`, and controls other than tab, LF and CR as two-digit decimal references.
fn escape_text(text: &str) -> String {
    escape(text, |c| {
        matches!(c, '&' | '<' | '>') || (c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
    })
}

/// The same for attributes: `&`, `<`, `"` and every control.
fn escape_attribute(text: &str) -> String {
    escape(text, |c| matches!(c, '&' | '<' | '"') || c < ' ')
}

fn escape(text: &str, special: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            _ if !special(c) => out.push(c),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push_str(&format!("&#{:02};", u32::from(c))),
        }
    }
    out
}

/// `getULCFromName` (`:2069-2079`): the first language with that exact name.
pub fn find<'a>(langs: &'a [UserLang], name: &str) -> Option<&'a UserLang> {
    langs.iter().find(|l| l.name == name)
}

/// The language a file gets, by `Buffer::setFileName` (`Buffer.cpp:313-330`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detected<L> {
    /// An index into the languages: the first one with the matched language's name.
    User(usize),
    Builtin(L),
    /// No extension, or nothing claims it. `LANG-NAME-1` and `LANG-HEAD-1` may still refine it.
    Text,
}

/// A user-defined language that claims the extension wins over `builtin`, the langs.xml lookup
/// (LANG-EXT-1, LANG-EXT-2). `file_name` is the last path component.
pub fn detect<L>(
    file_name: &str,
    langs: &[UserLang],
    dark_mode: bool,
    builtin: impl FnOnce(&str) -> Option<L>,
) -> Detected<L> {
    let Some(ext) = extension(file_name) else {
        return Detected::Text;
    };
    if let Some(i) = user_lang_for_ext(ext, file_name, langs, dark_mode) {
        let name = &langs[i].name;
        let first = langs.iter().position(|l| &l.name == name).unwrap_or(i);
        return Detected::User(first);
    }
    builtin(ext).map_or(Detected::Text, Detected::Builtin)
}

/// `PathFindExtension` as LANG-EXT-1 states it: after the last dot, unless a space or a path
/// separator follows it. `None` is no dot.
fn extension(file_name: &str) -> Option<&str> {
    let mut dot = None;
    for (i, b) in file_name.bytes().enumerate() {
        match b {
            b' ' | b'\\' | b'/' => dot = None,
            b'.' => dot = Some(i),
            _ => {}
        }
    }
    dot.map(|i| &file_name[i + 1..])
}

/// `getUserDefinedLangNameFromExt` (`:2020-2055`): each language's `ext` split at whitespace
/// (`cutString`, `:806-829`), compared ignoring ASCII case (`_wcsicmp`) with the extension, or
/// with the whole file name when it has a dot. The first match whose dark-mode flag is the
/// current mode wins; otherwise the last match.
fn user_lang_for_ext(ext: &str, file_name: &str, langs: &[UserLang], dark: bool) -> Option<usize> {
    if ext.is_empty() {
        return None;
    }
    let mut matched = None;
    for (i, lang) in langs.iter().enumerate() {
        let words = lang
            .ext
            .split([' ', '\t', '\n', '\u{b}', '\u{c}', '\r'])
            .filter(|w| !w.is_empty());
        for word in words {
            if word.eq_ignore_ascii_case(ext)
                || (file_name.contains('.') && word.eq_ignore_ascii_case(file_name))
            {
                matched = Some(i);
                if lang.dark_mode_theme == dark {
                    return Some(i);
                }
            }
        }
    }
    matched
}

/// The comment entries LexUser decodes from the `Comments` list (`LexUser.cxx:1401-1405`): line
/// open, line continue, line close, block open, block close. Each entry is one token list.
pub fn comments(list: &str) -> [Vec<Vec<String>>; 5] {
    let line_open = prefixed(list, *b"00", 0);
    let line_continue = prefixed(list, *b"01", line_open.len());
    let line_close = prefixed(list, *b"02", line_open.len());
    let block_open = prefixed(list, *b"03", 0);
    let block_close = prefixed(list, *b"04", block_open.len());
    [
        line_open,
        line_continue,
        line_close,
        block_open,
        block_close,
    ]
}

/// The eight delimiters' open, escape and close entries from the `Delimiters` list, prefixes
/// `00` to `23` (`LexUser.cxx:1407-1430`).
pub fn delimiters(list: &str) -> [[Vec<Vec<String>>; 3]; 8] {
    std::array::from_fn(|d| {
        let digits = |k: usize| {
            let n = (3 * d + k) as u8;
            [b'0' + n / 10, b'0' + n % 10]
        };
        let open = prefixed(list, digits(0), 0);
        let escape = prefixed(list, digits(1), open.len());
        let close = prefixed(list, digits(2), open.len());
        [open, escape, close]
    })
}

/// `GenerateVector` (`LexUser.cxx:697-751`): the entries after each two-digit `prefix` (at the
/// start or after a space, and not followed by a space), each split by [`sub_group`], padded with
/// empty entries to `min_len`.
pub fn prefixed(list: &str, prefix: [u8; 2], min_len: usize) -> Vec<Vec<String>> {
    let s = list.as_bytes();
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut entries = Vec::new();
    let mut temp = Vec::new();
    let (mut copy, mut in_group) = (false, false);
    let mut i = 0;
    while i < s.len() {
        if copy && !in_group && at(i) == b' ' {
            sub_group(&temp, false, &mut entries);
            temp.clear();
            copy = false;
        }
        if (at(i) == b' ' && at(i + 1) == prefix[0] && at(i + 2) == prefix[1] && at(i + 3) != b' ')
            || (i == 0 && at(0) == prefix[0] && at(1) == prefix[1] && at(2) != b' ')
        {
            if i > 0 {
                i += 1;
            }
            i += 2;
            copy = true;
            if at(i) == b'(' && at(i + 1) == b'(' {
                in_group = true;
            }
        }
        if in_group && at(i) == b')' && at(i + 1) == b')' {
            in_group = false;
        }
        if copy && i < s.len() {
            temp.push(s[i]);
        }
        i += 1;
    }
    if !s.is_empty() {
        sub_group(&temp, in_group, &mut entries);
    }
    entries.resize(entries.len().max(min_len), Vec::new());
    entries
}

/// `SubGroup` (`LexUser.cxx:623-695`): a `((…))` group, or the whole text when `group` is set,
/// splits at spaces with `EOL` standing for CRLF, LF and CR; anything else is one token. An
/// empty result adds no entry.
pub fn sub_group(s: &[u8], group: bool, entries: &mut Vec<Vec<String>>) {
    let mut group = group;
    let mut len = s.len();
    let mut i = 0;
    if len >= 2 && s[0] == b'(' && s[1] == b'(' {
        i = 2;
        group = true;
    }
    if len >= 2 && s[len - 1] == b')' && s[len - 2] == b')' {
        len -= 2;
    }
    let mut tokens = Vec::new();
    let mut push = |token: &[u8]| {
        if token == b"EOL" {
            tokens.extend(["\r\n", "\n", "\r"].map(String::from));
        } else {
            tokens.push(String::from_utf8_lossy(token).into_owned());
        }
    };
    if !group && !s.is_empty() {
        // The whole entry as written: `EOL` stands for line ends only inside a group.
        tokens.push(String::from_utf8_lossy(s).into_owned());
    } else {
        let mut temp = Vec::new();
        while i < len {
            if s[i] == b' ' {
                if !temp.is_empty() {
                    push(&temp);
                    temp.clear();
                }
            } else if i == len - 1 {
                temp.push(s[i]);
                push(&temp);
            } else {
                temp.push(s[i]);
            }
            i += 1;
        }
    }
    if !tokens.is_empty() {
        entries.push(tokens);
    }
}

#[cfg(test)]
#[rustfmt::skip]
mod expected_markdown;
#[cfg(test)]
mod tests;
