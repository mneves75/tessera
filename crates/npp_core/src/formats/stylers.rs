//! `stylers.xml` and the themes (chapter `docs/spec/02-formats/stylers.md`).

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use super::langs::keyword_class;
use super::xml::Tree;
use super::{FormatError, MAX_FILE_BYTES};

/// Maximum leading indentation width honoured when cloning or re-indenting model entries.
/// Inputs with deeper indentation fall back to `"    "` so a malformed file cannot amplify
/// into gigabytes of whitespace.
const MAX_INDENT_BYTES: usize = 64;

/// `COLORSTYLE_ALL` (`MISC/Common/NppConstants.h:314`): foreground and background applied.
pub const COLORSTYLE_ALL: i32 = 3;

/// `STYLE_NOT_USED` (`MISC/Common/NppConstants.h:310`).
pub const STYLE_NOT_USED: i32 = -1;

/// A colour as Notepad++ holds it: a `COLORREF` (`0x00BBGGRR`) with whatever high byte the
/// file's text left (`StyleArray::addStyler`, `Parameters.cpp:5490-5502`). A high byte of `0xFF`
/// means not set: the colour was absent, or its text was not hexadecimal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colour(pub u32);

impl Colour {
    /// `static_cast<COLORREF>(STYLE_NOT_USED)` (`Parameters.h:339-340`).
    pub const NOT_SET: Colour = Colour(0xFFFF_FFFF);

    /// The `fgColor` or `bgColor` text through `hexStrVal` (`Parameters.cpp:657-673`) and the
    /// `RGB()` swap: `"FF8000"` is red FF, green 80, blue 00.
    pub fn from_attribute(text: &str) -> Colour {
        let value = hex_str_val(text) as u32;
        Colour(
            ((value >> 16) & 0xFF)
                | (((value >> 8) & 0xFF) << 8)
                | ((value & 0xFF) << 16)
                | (value & 0xFF00_0000),
        )
    }

    /// Red, green and blue, or `None` when the high byte is `0xFF` (STYLE-READ-3).
    pub fn rgb(self) -> Option<[u8; 3]> {
        let [r, g, b, high] = self.0.to_le_bytes();
        (high != 0xFF).then_some([r, g, b])
    }

    /// What `writeStyle2Element` writes (`Parameters.cpp:8985-9001`): `RGBHEX` as six upper-case
    /// hexadecimal digits, or nothing when the high byte is `0xFF`.
    fn attribute_text(self) -> Option<String> {
        let [r, g, b, high] = self.0.to_le_bytes();
        (high != 0xFF).then(|| format!("{r:02X}{g:02X}{b:02X}"))
    }
}

/// `strVal(str, 16)` (`Parameters.cpp:657-668`): `""` is 0; otherwise `strtol` with base 16 and a
/// 32-bit `long` (Windows), and −1 unless every character was consumed.
fn hex_str_val(text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    // `isspace` in the "C" locale.
    while bytes
        .get(i)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'))
    {
        i += 1;
    }
    let negative = bytes.get(i) == Some(&b'-');
    if matches!(bytes.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    // A `0x` prefix counts only when a hexadecimal digit follows it.
    if bytes.get(i) == Some(&b'0')
        && matches!(bytes.get(i + 1), Some(b'x' | b'X'))
        && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        i += 2;
    }
    let digits_start = i;
    let mut magnitude: u64 = 0;
    while let Some(digit) = bytes.get(i).and_then(|&b| char::from(b).to_digit(16)) {
        magnitude = (magnitude * 16 + u64::from(digit)).min(1 << 33);
        i += 1;
    }
    if i == digits_start || i != bytes.len() {
        // No digits leaves the end at the start of the text, which is not its end.
        return -1;
    }
    if negative {
        if magnitude > 1 << 31 {
            i32::MIN
        } else {
            (-(magnitude as i64)) as i32
        }
    } else {
        magnitude.min(i32::MAX as u64) as i32
    }
}

/// One `<WordsStyle>` or `<WidgetStyle>`, as `StyleArray::addStyler` reads it into a `Style`
/// (`Parameters.cpp:5463-5530`, `Parameters.h:334-352`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    /// `styleID`.
    pub id: i32,
    /// `name` (`_styleDesc`), `""` when absent.
    pub name: String,
    pub fg: Colour,
    pub bg: Colour,
    /// `colorStyle`, default [`COLORSTYLE_ALL`].
    pub colour_style: i32,
    /// `fontName` when present (`_isFontEnabled`).
    pub font_name: Option<String>,
    /// `fontStyle`: bit 1 bold, 2 italic, 4 underline; [`STYLE_NOT_USED`] when absent.
    pub font_style: i32,
    /// `fontSize` in points; [`STYLE_NOT_USED`] when absent, 0 when empty.
    pub font_size: i32,
    /// `nesting`, default 0 (`FONTSTYLE_NONE`).
    pub nesting: i32,
    /// `keywordClass` through `getKwClassFromName`.
    pub keyword_class: Option<usize>,
    /// The style's own keywords: the first child's value.
    pub keywords: String,
}

impl Style {
    fn read(tree: &Tree, node: usize, id: i32) -> Style {
        Style {
            id,
            name: tree.attribute(node, "name").unwrap_or("").to_owned(),
            fg: tree
                .attribute(node, "fgColor")
                .map_or(Colour::NOT_SET, Colour::from_attribute),
            bg: tree
                .attribute(node, "bgColor")
                .map_or(Colour::NOT_SET, Colour::from_attribute),
            colour_style: tree.int_attribute(node, "colorStyle", COLORSTYLE_ALL),
            font_name: tree.attribute(node, "fontName").map(str::to_owned),
            font_style: tree.int_attribute(node, "fontStyle", STYLE_NOT_USED),
            font_size: tree.int_attribute(node, "fontSize", STYLE_NOT_USED),
            nesting: tree.int_attribute(node, "nesting", 0),
            keyword_class: tree.attribute(node, "keywordClass").and_then(keyword_class),
            keywords: tree.first_child_value(node).unwrap_or("").to_owned(),
        }
    }

    /// `NppParameters::writeStyle2Element` (`Parameters.cpp:8983-9044`).
    fn write(&self, tree: &mut Tree, node: usize) {
        if let Some(text) = self.fg.attribute_text() {
            tree.set_attribute(node, "fgColor", &text);
        }
        if let Some(text) = self.bg.attribute_text() {
            tree.set_attribute(node, "bgColor", &text);
        }
        if self.colour_style == COLORSTYLE_ALL {
            tree.remove_attribute(node, "colorStyle");
        } else {
            tree.set_attribute(node, "colorStyle", &self.colour_style.to_string());
        }
        // The font name is written only over a different, existing one.
        if let Some(font) = self.font_name.as_deref().filter(|f| !f.is_empty())
            && tree
                .attribute(node, "fontName")
                .is_some_and(|old| old != font)
        {
            tree.set_attribute(node, "fontName", font);
        }
        if self.font_size != STYLE_NOT_USED {
            let text = match self.font_size {
                0 => String::new(),
                size => size.to_string(),
            };
            tree.set_attribute(node, "fontSize", &text);
        }
        if self.font_style != STYLE_NOT_USED {
            tree.set_attribute(node, "fontStyle", &self.font_style.to_string());
        }
        tree.set_last_child_value(node, &self.keywords);
    }
}

/// One `<LexerType>` (`LexerStylerArray::addLexerStyler`, `Parameters.cpp:5437-5461`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexerStyler {
    /// `name`: a `langs.xml` language name.
    pub name: String,
    /// `desc`: the Style Configurator's label.
    pub desc: String,
    /// `ext`: the user's extensions for this lexer (LANG-EXT-2, step 1).
    pub user_ext: String,
    /// The `<WordsStyle>` elements that have a `styleID`, in order.
    pub styles: Vec<Style>,
}

impl LexerStyler {
    /// `StyleArray::findByName`: the first style called `name`.
    pub fn style(&self, name: &str) -> Option<&Style> {
        self.styles.iter().find(|s| s.name == name)
    }
}

/// What Notepad++ holds of a styles file (`feedStylerArray`, `Parameters.cpp:5276-5324`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stylers {
    /// The `<LexerType>` elements that have a `name`, in file order, so each one writes back to
    /// its own element (STYLE-WRITE-3). Notepad++ holds them sorted; [`Stylers::sorted_lexers`]
    /// is that order.
    pub lexers: Vec<LexerStyler>,
    /// The `<WidgetStyle>` elements, the first of each name.
    pub widgets: Vec<Style>,
}

impl Stylers {
    /// `getLexerStylerByName`: the first lexer called `name` in the sorted order.
    pub fn lexer(&self, name: &str) -> Option<&LexerStyler> {
        self.sorted_lexers().find(|l| l.name == name)
    }

    /// The lexers as Notepad++ holds them: sorted by `desc`, *Search result* last
    /// (`LexerStylerArray::sort`, `Parameters.h:487-489`), equal descriptions in file order.
    pub fn sorted_lexers(&self) -> impl Iterator<Item = &LexerStyler> {
        let mut order: Vec<&LexerStyler> = self.lexers.iter().collect();
        order.sort_by(|l, r| by_desc(&l.desc, &r.desc));
        order.into_iter()
    }

    /// `findByName` on the widget styles.
    pub fn widget(&self, name: &str) -> Option<&Style> {
        self.widgets.iter().find(|s| s.name == name)
    }
}

/// A `stylers.xml` or theme file: the model and the document it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StylersFile {
    pub stylers: Stylers,
    tree: Tree,
}

impl StylersFile {
    /// `feedStylerArray` over the file. Without `<LexerStyles>` nothing is read, the global
    /// styles included; without `<GlobalStyles>` the lexers are kept (`:5278-5279`, `:5302-5303`).
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let tree = Tree::parse(bytes)?;
        let root = tree
            .root_element("NotepadPlus")
            .ok_or(FormatError::WrongRoot)?;
        let mut stylers = Stylers::default();
        if let Some(lexers) = tree.first_child_named(root, "LexerStyles") {
            for node in tree.children_named(lexers, "LexerType") {
                let Some(name) = tree.attribute(node, "name") else {
                    continue;
                };
                let styles = tree
                    .children_named(node, "WordsStyle")
                    .filter_map(|style| {
                        let id = tree.int_attribute(style, "styleID", -1);
                        (id != -1).then(|| Style::read(&tree, style, id))
                    })
                    .collect();
                stylers.lexers.push(LexerStyler {
                    name: name.to_owned(),
                    desc: tree.attribute(node, "desc").unwrap_or("").to_owned(),
                    user_ext: tree.attribute(node, "ext").unwrap_or("").to_owned(),
                    styles,
                });
            }
            if let Some(globals) = tree.first_child_named(root, "GlobalStyles") {
                // The names already read, for `findByName` (`:5312-5314`) in constant time.
                let mut names: HashSet<String> = HashSet::new();
                for node in tree.children_named(globals, "WidgetStyle") {
                    if let Some(name) = tree.attribute(node, "name")
                        && names.contains(name)
                    {
                        continue;
                    }
                    let id = tree.int_attribute(node, "styleID", -1);
                    if id != -1 {
                        let style = Style::read(&tree, node, id);
                        names.insert(style.name.clone());
                        stylers.widgets.push(style);
                    }
                }
            }
        }
        Ok(StylersFile { stylers, tree })
    }

    /// The file `NppParameters::writeStyles` saves (`Parameters.cpp:8847-8941`): each
    /// `<LexerType>` the model has gets its `ext`, each of its `<WordsStyle>` elements the model
    /// has is rewritten by `writeStyle2Element`, so is each `<WidgetStyle>`, and the rest of the
    /// document is kept as read.
    ///
    /// Tessera deviation (data safety): upstream finds a lexer and a style by name
    /// (`getLexerStylerByName`, `findByName`), so when a lexer has two styles of one name, as
    /// Bespin's `raku` has two `DEFAULT`, both elements get the first one's colours and the second
    /// is lost. Here the n-th lexer or style of a name writes the n-th element of that name; with
    /// unique names the two are the same. Widget styles keep upstream's lookup: the reader keeps
    /// only the first of a name, so nothing is lost.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut tree = self.tree.clone();
        let Some(root) = tree.root_element("NotepadPlus") else {
            return tree.to_bytes();
        };
        if let Some(lexers) = tree.first_child_named(root, "LexerStyles") {
            let mut by_name = Occurrences::new(self.stylers.lexers.iter().map(|l| (&*l.name, l)));
            let nodes: Vec<usize> = tree.children_named(lexers, "LexerType").collect();
            for node in nodes {
                let name = tree.attribute(node, "name").unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let Some(lexer) = by_name.next(name) else {
                    continue;
                };
                tree.set_attribute(node, "ext", &lexer.user_ext);
                let mut styles = Occurrences::new(lexer.styles.iter().map(|s| (&*s.name, s)));
                let style_nodes: Vec<usize> = tree.children_named(node, "WordsStyle").collect();
                for style_node in style_nodes {
                    // Only the elements the reader kept count (STYLE-READ-2).
                    if tree.int_attribute(style_node, "styleID", -1) == -1 {
                        continue;
                    }
                    let style_name = tree.attribute(style_node, "name").unwrap_or("");
                    if let Some(style) = styles.next(style_name) {
                        style.write(&mut tree, style_node);
                    }
                }
            }
        }
        if let Some(globals) = tree.first_child_named(root, "GlobalStyles") {
            let mut first: HashMap<&str, &Style> = HashMap::new();
            for style in &self.stylers.widgets {
                first.entry(&style.name).or_insert(style);
            }
            let nodes: Vec<usize> = tree.children_named(globals, "WidgetStyle").collect();
            for node in nodes {
                let name = tree.attribute(node, "name").unwrap_or("");
                if let Some(style) = first.get(name) {
                    style.write(&mut tree, node);
                }
            }
        }
        tree.to_bytes()
    }
}

/// The items of each name in order, handed out one per element of that name: the n-th element
/// called `x` gets the n-th item called `x` (STYLE-WRITE-3), in constant time per element.
struct Occurrences<'a, T> {
    items: HashMap<&'a str, std::collections::VecDeque<&'a T>>,
}

impl<'a, T> Occurrences<'a, T> {
    fn new(items: impl Iterator<Item = (&'a str, &'a T)>) -> Self {
        let mut map: HashMap<&'a str, std::collections::VecDeque<&'a T>> = HashMap::new();
        for (name, item) in items {
            map.entry(name).or_default().push_back(item);
        }
        Occurrences { items: map }
    }

    fn next(&mut self, name: &str) -> Option<&'a T> {
        self.items.get_mut(name)?.pop_front()
    }
}

/// `SortLexersInAlphabeticalOrder` (`Parameters.h:453-461`): `wcscmp` on `desc`, with
/// *Search result* after everything. Upstream's `std::sort` leaves equal descriptions in an
/// unspecified order; Tessera keeps them in file order.
fn by_desc(l: &str, r: &str) -> Ordering {
    const SEARCH_RESULT: &str = "Search result";
    match (l == SEARCH_RESULT, r == SEARCH_RESULT) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => l.encode_utf16().cmp(r.encode_utf16()),
    }
}

/// Merges missing `<WidgetStyle>`, `<LexerType>`, `<WordsStyle>`, and missing attributes from
/// `model_xml` into `user_xml` when the model's `<NotepadPlus modelDate="…">` is newer than the
/// user file's (`NppParameters::updateFromModelXml`, `Parameters.cpp:2195`). Preserves existing
/// user values, comments, attribute order, quoting, line endings, and indentation.
///
/// Returns `Ok(None)` when `user_xml` is already up to date (`user modelDate >= model modelDate`,
/// or the model carries no positive `modelDate`).
pub fn merge_stylers_from_model(
    user_xml: &str,
    model_xml: &str,
) -> Result<Option<String>, FormatError> {
    let model_tree = Tree::parse(model_xml.as_bytes())?;
    model_tree
        .root_element("NotepadPlus")
        .ok_or(FormatError::WrongRoot)?;
    let user_tree = Tree::parse(user_xml.as_bytes())?;
    user_tree
        .root_element("NotepadPlus")
        .ok_or(FormatError::WrongRoot)?;

    let m = XmlDoc::scan(model_xml)?;
    let u = XmlDoc::scan(user_xml)?;
    let model_date_str = m.attr_value(m.root, "modelDate");
    let v_model = parse_model_date(model_date_str.as_deref());
    let v_user = parse_model_date(u.attr_value(u.root, "modelDate").as_deref());
    if v_model <= 0 || v_user >= v_model {
        return Ok(None);
    }
    let model_date = model_date_str.ok_or_else(|| FormatError::Xml("missing modelDate".into()))?;

    let mut merger = StylersMerger::new(&u, &m);
    merger.merge_all()?;
    merger.set_attr_value(u.root, "modelDate", escape_xml_attr(&model_date))?;
    let merged = merger.apply()?;

    Tree::parse(merged.as_bytes())?
        .root_element("NotepadPlus")
        .ok_or(FormatError::WrongRoot)?;
    Ok(Some(merged))
}

fn parse_model_date(raw: Option<&str>) -> i64 {
    let Some(raw) = raw else {
        return 0;
    };
    let s = raw.trim_start();
    let (sign, rest) = if let Some(r) = s.strip_prefix('-') {
        (-1_i64, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (1_i64, r)
    } else {
        (1_i64, s)
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return 0;
    }
    digits.parse::<i64>().map_or(0, |v| v.saturating_mul(sign))
}

struct XmlAttr {
    name: Range<usize>,
    value: Range<usize>,
    quote: char,
}

struct XmlElem {
    name: Range<usize>,
    start: usize,
    attrs_end: usize,
    start_tag_end: usize,
    content_start: usize,
    content_end: usize,
    end: usize,
    self_closing: bool,
    parent: Option<usize>,
    attrs: Vec<XmlAttr>,
    children: Vec<usize>,
}

struct XmlDoc<'a> {
    text: &'a str,
    elems: Vec<XmlElem>,
    root: usize,
}

fn is_xml_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

impl<'a> XmlDoc<'a> {
    fn scan(text: &'a str) -> Result<Self, FormatError> {
        let bytes = text.as_bytes();
        let mut i = if text.starts_with('\u{FEFF}') {
            '\u{FEFF}'.len_utf8()
        } else {
            0
        };
        let mut elems: Vec<XmlElem> = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let mut root: Option<usize> = None;

        while i < bytes.len() {
            if bytes[i] != b'<' {
                i += 1;
                continue;
            }
            if let Some(next) = skip_special_markup(text, i)? {
                i = next;
                continue;
            }
            if text[i..].starts_with("</") {
                i = scan_end_tag(text, i, &mut elems, &mut stack)?;
                continue;
            }
            let (elem, next, is_self_closing) = scan_start_tag(text, i, stack.last().copied())?;
            let idx = elems.len();
            let parent = elem.parent;
            elems.push(elem);
            if let Some(p) = parent {
                elems[p].children.push(idx);
            } else if root.is_some() {
                return Err(FormatError::Xml("multiple root elements".into()));
            } else {
                root = Some(idx);
            }
            if !is_self_closing {
                stack.push(idx);
            }
            i = next;
        }
        if !stack.is_empty() {
            return Err(FormatError::Xml("unclosed XML element".into()));
        }
        let root = root.ok_or(FormatError::WrongRoot)?;
        Ok(Self { text, elems, root })
    }

    fn slice(&self, range: &Range<usize>) -> &'a str {
        &self.text[range.clone()]
    }

    fn name(&self, elem: usize) -> &'a str {
        self.slice(&self.elems[elem].name)
    }

    fn attr(&self, elem: usize, name: &str) -> Option<&XmlAttr> {
        self.elems[elem]
            .attrs
            .iter()
            .find(|a| self.slice(&a.name) == name)
    }

    fn attr_value(&self, elem: usize, name: &str) -> Option<Cow<'a, str>> {
        self.attr(elem, name)
            .map(|a| decode_xml_attr(self.slice(&a.value)))
    }

    fn children_named<'b>(
        &'b self,
        elem: usize,
        name: &'b str,
    ) -> impl Iterator<Item = usize> + 'b {
        self.elems[elem]
            .children
            .iter()
            .copied()
            .filter(move |&c| self.name(c) == name)
    }

    fn first_child_named(&self, elem: usize, name: &str) -> Option<usize> {
        self.children_named(elem, name).next()
    }

    fn content(&self, elem: usize) -> &'a str {
        let e = &self.elems[elem];
        &self.text[e.content_start..e.content_end]
    }

    fn indent_of(&self, elem: usize) -> Option<&'a str> {
        let bytes = self.text.as_bytes();
        let start = self.elems[elem].start;
        let bom_end = if self.text.starts_with('\u{FEFF}') {
            '\u{FEFF}'.len_utf8()
        } else {
            0
        };
        let mut k = start;
        while k > bom_end && matches!(bytes[k - 1], b' ' | b'\t') {
            k -= 1;
            if start - k > MAX_INDENT_BYTES {
                return None;
            }
        }
        if k > bom_end && !matches!(bytes[k - 1], b'\n' | b'\r') {
            return None;
        }
        Some(&self.text[k..start])
    }
}

fn skip_special_markup(text: &str, i: usize) -> Result<Option<usize>, FormatError> {
    let rest = &text[i..];
    if let Some(after) = rest.strip_prefix("<!--") {
        let end = after
            .find("-->")
            .ok_or_else(|| FormatError::Xml("unclosed comment".into()))?;
        return Ok(Some(i + 4 + end + 3));
    }
    if let Some(after) = rest.strip_prefix("<![CDATA[") {
        let end = after
            .find("]]>")
            .ok_or_else(|| FormatError::Xml("unclosed CDATA".into()))?;
        return Ok(Some(i + 9 + end + 3));
    }
    if let Some(after) = rest.strip_prefix("<?") {
        let end = after
            .find("?>")
            .ok_or_else(|| FormatError::Xml("unclosed processing instruction".into()))?;
        return Ok(Some(i + 2 + end + 2));
    }
    if rest.starts_with("<!") {
        let bytes = text.as_bytes();
        let mut depth = 0_i32;
        let mut j = i + 2;
        while j < bytes.len() {
            match bytes[j] {
                b'[' => depth += 1,
                b']' => depth -= 1,
                b'>' if depth <= 0 => return Ok(Some(j + 1)),
                _ => {}
            }
            j += 1;
        }
        return Err(FormatError::Xml("unclosed DOCTYPE".into()));
    }
    Ok(None)
}

fn scan_end_tag(
    text: &str,
    i: usize,
    elems: &mut [XmlElem],
    stack: &mut Vec<usize>,
) -> Result<usize, FormatError> {
    let bytes = text.as_bytes();
    let ns = i + 2;
    let mut j = ns;
    while j < bytes.len() && !is_xml_space(bytes[j]) && bytes[j] != b'>' {
        j += 1;
    }
    let name_range = ns..j;
    while j < bytes.len() && bytes[j] != b'>' {
        j += 1;
    }
    if j >= bytes.len() {
        return Err(FormatError::Xml("unclosed end tag".into()));
    }
    let top_idx = stack
        .pop()
        .ok_or_else(|| FormatError::Xml("unexpected end tag".into()))?;
    let top = &mut elems[top_idx];
    if text[top.name.clone()] != text[name_range] {
        return Err(FormatError::Xml("mismatched end tag".into()));
    }
    top.content_end = i;
    top.end = j + 1;
    Ok(j + 1)
}

fn scan_start_tag(
    text: &str,
    i: usize,
    parent: Option<usize>,
) -> Result<(XmlElem, usize, bool), FormatError> {
    let bytes = text.as_bytes();
    let ns = i + 1;
    let mut j = ns;
    while j < bytes.len() && !is_xml_space(bytes[j]) && bytes[j] != b'>' && bytes[j] != b'/' {
        j += 1;
    }
    if j == ns {
        return Err(FormatError::Xml("empty element name".into()));
    }
    let name = ns..j;
    let mut attrs_end = j;
    let mut attrs = Vec::new();
    let mut self_closing = false;

    loop {
        while j < bytes.len() && is_xml_space(bytes[j]) {
            j += 1;
        }
        if j >= bytes.len() {
            return Err(FormatError::Xml("unclosed start tag".into()));
        }
        match bytes[j] {
            b'/' => {
                if bytes.get(j + 1) == Some(&b'>') {
                    self_closing = true;
                    j += 2;
                    break;
                }
                return Err(FormatError::Xml("stray '/' in start tag".into()));
            }
            b'>' => {
                j += 1;
                break;
            }
            _ => {
                let (attr, next) = scan_attr(text, j)?;
                attrs_end = next;
                j = next;
                attrs.push(attr);
            }
        }
    }

    let elem = XmlElem {
        name,
        start: i,
        attrs_end,
        start_tag_end: j,
        content_start: j,
        content_end: if self_closing { j } else { 0 },
        end: if self_closing { j } else { 0 },
        self_closing,
        parent,
        attrs,
        children: Vec::new(),
    };
    Ok((elem, j, self_closing))
}

fn scan_attr(text: &str, mut j: usize) -> Result<(XmlAttr, usize), FormatError> {
    let bytes = text.as_bytes();
    let attr_start = j;
    while j < bytes.len()
        && !is_xml_space(bytes[j])
        && bytes[j] != b'='
        && bytes[j] != b'>'
        && bytes[j] != b'/'
    {
        j += 1;
    }
    if j == attr_start {
        return Err(FormatError::Xml("empty attribute name".into()));
    }
    let name = attr_start..j;
    while j < bytes.len() && is_xml_space(bytes[j]) {
        j += 1;
    }
    if bytes.get(j) != Some(&b'=') {
        return Err(FormatError::Xml("expected '=' in attribute".into()));
    }
    j += 1;
    while j < bytes.len() && is_xml_space(bytes[j]) {
        j += 1;
    }
    let quote = match bytes.get(j) {
        Some(&b'"') => '"',
        Some(&b'\'') => '\'',
        _ => return Err(FormatError::Xml("expected quote in attribute".into())),
    };
    j += 1;
    let val_start = j;
    while j < bytes.len() && bytes[j] != quote as u8 {
        j += 1;
    }
    if j >= bytes.len() {
        return Err(FormatError::Xml("unclosed attribute quote".into()));
    }
    let value = val_start..j;
    Ok((XmlAttr { name, value, quote }, j + 1))
}

fn detect_eol(text: &str) -> &'static str {
    if let Some(lf) = text.find('\n') {
        if lf > 0 && text.as_bytes()[lf - 1] == b'\r' {
            "\r\n"
        } else {
            "\n"
        }
    } else if text.contains('\r') {
        "\r"
    } else {
        "\n"
    }
}

fn detect_indent_unit<'a>(doc: &XmlDoc<'a>) -> &'a str {
    for (idx, elem) in doc.elems.iter().enumerate() {
        let Some(parent) = elem.parent else {
            continue;
        };
        if let (Some(ci), Some(pi)) = (doc.indent_of(idx), doc.indent_of(parent))
            && ci.len() > pi.len()
            && let Some(step) = ci.strip_prefix(pi)
            && step.len() <= MAX_INDENT_BYTES
        {
            return step;
        }
    }
    "    "
}

fn decode_xml_attr(raw: &str) -> Cow<'_, str> {
    if !raw.contains('&') {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let entity = &after_amp[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .filter(|&cp| is_xml_char(cp))
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .filter(|&cp| is_xml_char(cp))
                    .and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn is_xml_char(cp: u32) -> bool {
    matches!(
        cp,
        0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
    )
}

fn escape_xml_attr(raw: &str) -> Cow<'_, str> {
    if !raw.contains(['&', '<', '>', '"', '\'']) {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    Cow::Owned(out)
}

struct XmlLines<'a> {
    rest: Option<&'a str>,
}

impl<'a> Iterator for XmlLines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let s = self.rest?;
        match s.find(['\r', '\n']) {
            None => {
                self.rest = None;
                Some(s)
            }
            Some(pos) => {
                let line = &s[..pos];
                let skip =
                    if s.as_bytes()[pos] == b'\r' && s.as_bytes().get(pos + 1) == Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                self.rest = Some(&s[pos + skip..]);
                Some(line)
            }
        }
    }
}

fn widget_key<'a>(doc: &XmlDoc<'a>, elem: usize) -> Cow<'a, str> {
    if let Some(sid) = doc.attr_value(elem, "styleID")
        && let Ok(v) = sid.trim().parse::<i32>()
        && v > 0
        && v <= 256
    {
        return Cow::Owned(v.to_string());
    }
    doc.attr_value(elem, "name").unwrap_or(Cow::Borrowed(""))
}

#[derive(Default)]
struct Pending<'a> {
    attrs: Vec<(&'a str, Cow<'a, str>, char)>,
    children: Vec<(usize, Option<usize>)>,
}

struct TextEdit {
    loc: usize,
    len: usize,
    text: String,
    seq: usize,
}

struct StylersMerger<'a> {
    u: &'a XmlDoc<'a>,
    m: &'a XmlDoc<'a>,
    eol: &'static str,
    unit: &'a str,
    model_unit: &'a str,
    pend: BTreeMap<usize, Pending<'a>>,
    edits: Vec<TextEdit>,
    seq: usize,
    output_bytes: usize,
}

impl<'a> StylersMerger<'a> {
    fn new(u: &'a XmlDoc<'a>, m: &'a XmlDoc<'a>) -> Self {
        Self {
            u,
            m,
            eol: detect_eol(u.text),
            unit: detect_indent_unit(u),
            model_unit: detect_indent_unit(m),
            pend: BTreeMap::new(),
            edits: Vec::new(),
            seq: 0,
            output_bytes: u.text.len(),
        }
    }

    fn remaining_budget(&self) -> usize {
        MAX_FILE_BYTES.saturating_sub(self.output_bytes)
    }

    fn check_output_budget(&self, extra: usize) -> Result<(), FormatError> {
        let next = self.output_bytes.saturating_add(extra);
        if next > MAX_FILE_BYTES {
            return Err(FormatError::TooLarge(next));
        }
        Ok(())
    }

    fn push_edit(&mut self, loc: usize, len: usize, text: String) -> Result<(), FormatError> {
        let next = self
            .output_bytes
            .saturating_sub(len)
            .saturating_add(text.len());
        if next > MAX_FILE_BYTES {
            return Err(FormatError::TooLarge(next));
        }
        self.output_bytes = next;
        self.edits.push(TextEdit {
            loc,
            len,
            text,
            seq: self.seq,
        });
        self.seq += 1;
        Ok(())
    }

    fn add_attr(&mut self, elem: usize, name: &'a str, value: Cow<'a, str>, quote: char) {
        self.pend
            .entry(elem)
            .or_default()
            .attrs
            .push((name, value, quote));
    }

    fn set_attr_value(
        &mut self,
        elem: usize,
        name: &'a str,
        value: Cow<'a, str>,
    ) -> Result<(), FormatError> {
        if let Some(attr) = self.u.attr(elem, name) {
            self.push_edit(attr.value.start, attr.value.len(), value.into_owned())?;
        } else {
            self.add_attr(elem, name, value, '"');
        }
        Ok(())
    }

    fn add_child(&mut self, parent: usize, src_elem: usize, before: Option<usize>) {
        self.pend
            .entry(parent)
            .or_default()
            .children
            .push((src_elem, before));
    }

    fn merge_missing_attrs(&mut self, user_elem: usize, model_elem: usize) {
        for attr in &self.m.elems[model_elem].attrs {
            let name = self.m.slice(&attr.name);
            if self.u.attr(user_elem, name).is_none() {
                self.add_attr(
                    user_elem,
                    name,
                    Cow::Borrowed(self.m.slice(&attr.value)),
                    attr.quote,
                );
            }
        }
    }

    fn merge_all(&mut self) -> Result<(), FormatError> {
        let gs_u = self
            .u
            .first_child_named(self.u.root, "GlobalStyles")
            .ok_or_else(|| FormatError::Xml("missing <GlobalStyles>".into()))?;
        let gs_m = self
            .m
            .first_child_named(self.m.root, "GlobalStyles")
            .ok_or_else(|| FormatError::Xml("missing <GlobalStyles>".into()))?;
        let ls_u = self
            .u
            .first_child_named(self.u.root, "LexerStyles")
            .ok_or_else(|| FormatError::Xml("missing <LexerStyles>".into()))?;
        let ls_m = self
            .m
            .first_child_named(self.m.root, "LexerStyles")
            .ok_or_else(|| FormatError::Xml("missing <LexerStyles>".into()))?;

        self.merge_global_styles(gs_u, gs_m);
        self.merge_lexer_styles(ls_u, ls_m);
        Ok(())
    }

    fn merge_global_styles(&mut self, gs_u: usize, gs_m: usize) {
        let mut user_widgets: HashMap<String, usize> = HashMap::new();
        for w in self.u.children_named(gs_u, "WidgetStyle") {
            let key = widget_key(self.u, w);
            if !key.is_empty() {
                user_widgets.entry(key.into_owned()).or_insert(w);
            }
        }
        for mw in self.m.children_named(gs_m, "WidgetStyle") {
            let key = widget_key(self.m, mw);
            if key.is_empty() {
                continue;
            }
            if let Some(&uw) = user_widgets.get(key.as_ref()) {
                self.merge_missing_attrs(uw, mw);
            } else {
                self.add_child(gs_u, mw, None);
            }
        }
    }

    fn merge_lexer_styles(&mut self, ls_u: usize, ls_m: usize) {
        let mut user_lexers: HashMap<Cow<'_, str>, usize> = HashMap::new();
        for l in self.u.children_named(ls_u, "LexerType") {
            if let Some(name) = self.u.attr_value(l, "name") {
                user_lexers.entry(name).or_insert(l);
            }
        }
        let search_result = user_lexers.get("searchResult").copied();

        for ml in self.m.children_named(ls_m, "LexerType") {
            let Some(lex_name) = self.m.attr_value(ml, "name") else {
                continue;
            };
            let Some(&ul) = user_lexers.get(lex_name.as_ref()) else {
                let before = search_result.filter(|_| lex_name != "searchResult");
                self.add_child(ls_u, ml, before);
                continue;
            };
            self.merge_words_styles(ul, ml);
        }
    }

    fn merge_words_styles(&mut self, ul: usize, ml: usize) {
        let mut user_styles: HashMap<Cow<'_, str>, usize> = HashMap::new();
        for ws in self.u.children_named(ul, "WordsStyle") {
            if let Some(sid) = self.u.attr_value(ws, "styleID") {
                user_styles.entry(sid).or_insert(ws);
            }
        }
        for mws in self.m.children_named(ml, "WordsStyle") {
            let Some(sid) = self.m.attr_value(mws, "styleID").filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(&uws) = user_styles.get(sid.as_ref()) {
                self.merge_missing_attrs(uws, mws);
            } else {
                self.add_child(ul, mws, None);
            }
        }
    }

    fn clone_text(&self, src_elem: usize, indent: &str) -> Result<String, FormatError> {
        let elem = &self.m.elems[src_elem];
        let raw = &self.m.text[elem.start..elem.end];
        let model_indent = self.m.indent_of(src_elem).unwrap_or("");
        let remaining = self.remaining_budget();
        let mut out = String::with_capacity(raw.len().min(remaining));
        let push_checked = |out: &mut String, s: &str| -> Result<(), FormatError> {
            let next_len = out.len().saturating_add(s.len());
            if next_len > remaining {
                return Err(FormatError::TooLarge(
                    self.output_bytes.saturating_add(next_len),
                ));
            }
            out.push_str(s);
            Ok(())
        };
        for (idx, line) in (XmlLines { rest: Some(raw) }).enumerate() {
            if idx > 0 {
                push_checked(&mut out, self.eol)?;
            }
            if idx > 0
                && !line.is_empty()
                && let Some(mut rest) = line.strip_prefix(model_indent)
            {
                push_checked(&mut out, indent)?;
                while !self.model_unit.is_empty()
                    && let Some(tail) = rest.strip_prefix(self.model_unit)
                {
                    push_checked(&mut out, self.unit)?;
                    rest = tail;
                }
                push_checked(&mut out, rest)?;
            } else {
                push_checked(&mut out, line)?;
            }
        }
        Ok(out)
    }

    fn child_indent_for(&self, elem: usize) -> String {
        let pi = self.u.indent_of(elem).unwrap_or("");
        if let Some(&last) = self.u.elems[elem].children.last()
            && let Some(ci) = self.u.indent_of(last)
        {
            return ci.to_owned();
        }
        if pi.len() + self.unit.len() > MAX_INDENT_BYTES {
            return "    ".to_owned();
        }
        format!("{pi}{}", self.unit)
    }

    fn emit(&mut self) -> Result<(), FormatError> {
        let pend = std::mem::take(&mut self.pend);
        for (elem, pending) in pend {
            let x = &self.u.elems[elem];
            let pi = self.u.indent_of(elem).unwrap_or("");
            let ci = self.child_indent_for(elem);

            let mut attr_text = String::new();
            for (name, value, quote) in pending.attrs {
                let added = 1 + name.len() + 2 + value.len() + 1;
                self.check_output_budget(attr_text.len().saturating_add(added))?;
                attr_text.push(' ');
                attr_text.push_str(name);
                attr_text.push('=');
                attr_text.push(quote);
                attr_text.push_str(value.as_ref());
                attr_text.push(quote);
            }

            let mut appended = String::new();
            for (src_elem, before) in pending.children {
                if let Some(before_elem) = before {
                    let bi = self.u.indent_of(before_elem).unwrap_or(&ci);
                    let cloned = self.clone_text(src_elem, bi)?;
                    self.check_output_budget(
                        attr_text
                            .len()
                            .saturating_add(appended.len())
                            .saturating_add(cloned.len())
                            .saturating_add(self.eol.len())
                            .saturating_add(bi.len()),
                    )?;
                    let text = format!("{cloned}{}{bi}", self.eol);
                    self.push_edit(self.u.elems[before_elem].start, 0, text)?;
                } else {
                    let cloned = self.clone_text(src_elem, &ci)?;
                    self.check_output_budget(
                        attr_text
                            .len()
                            .saturating_add(appended.len())
                            .saturating_add(self.eol.len())
                            .saturating_add(ci.len())
                            .saturating_add(cloned.len()),
                    )?;
                    appended.push_str(self.eol);
                    appended.push_str(&ci);
                    appended.push_str(&cloned);
                }
            }

            if x.self_closing && !appended.is_empty() {
                let name = self.u.name(elem);
                let replaced_len = x.start_tag_end - x.attrs_end;
                let extra = attr_text.len()
                    + 1
                    + appended.len()
                    + self.eol.len()
                    + pi.len()
                    + 2
                    + name.len()
                    + 1;
                if self
                    .output_bytes
                    .saturating_sub(replaced_len)
                    .saturating_add(extra)
                    > MAX_FILE_BYTES
                {
                    return Err(FormatError::TooLarge(
                        self.output_bytes
                            .saturating_sub(replaced_len)
                            .saturating_add(extra),
                    ));
                }
                let text = format!("{attr_text}>{appended}{eol}{pi}</{name}>", eol = self.eol,);
                self.push_edit(x.attrs_end, replaced_len, text)?;
                continue;
            }
            if !attr_text.is_empty() {
                self.push_edit(x.attrs_end, 0, attr_text)?;
            }
            if !appended.is_empty() {
                if let Some(&last_child) = x.children.last() {
                    self.push_edit(self.u.elems[last_child].end, 0, appended)?;
                } else {
                    let multiline = self.u.content(elem).contains(['\r', '\n']);
                    let text = if multiline {
                        appended
                    } else {
                        self.check_output_budget(
                            appended
                                .len()
                                .saturating_add(self.eol.len())
                                .saturating_add(pi.len()),
                        )?;
                        format!("{appended}{}{pi}", self.eol)
                    };
                    self.push_edit(x.content_start, 0, text)?;
                }
            }
        }
        Ok(())
    }

    fn apply(mut self) -> Result<String, FormatError> {
        self.emit()?;
        self.edits.sort_by_key(|ed| (ed.loc, ed.seq));

        let mut final_len = 0_usize;
        let mut cursor = 0_usize;
        for ed in &self.edits {
            debug_assert!(ed.loc >= cursor, "overlapping or out-of-order edit");
            final_len = final_len
                .saturating_add(ed.loc.saturating_sub(cursor))
                .saturating_add(ed.text.len());
            cursor = ed.loc + ed.len;
        }
        final_len = final_len.saturating_add(self.u.text.len().saturating_sub(cursor));
        if final_len > MAX_FILE_BYTES {
            return Err(FormatError::TooLarge(final_len));
        }

        let mut out = String::with_capacity(final_len);
        let mut cursor = 0_usize;
        for ed in &self.edits {
            out.push_str(&self.u.text[cursor..ed.loc]);
            out.push_str(&ed.text);
            cursor = ed.loc + ed.len;
        }
        out.push_str(&self.u.text[cursor..]);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// STYLE-05: `hexStrVal` and the `RGB()` swap, worked by hand from `strtol`.
    #[test]
    fn colour_text_follows_hex_str_val() {
        assert_eq!(
            Colour::from_attribute("FF8000").rgb(),
            Some([0xFF, 0x80, 0x00])
        );
        assert_eq!(Colour::from_attribute("").rgb(), Some([0, 0, 0]));
        assert_eq!(
            Colour::from_attribute("FFF").rgb(),
            Some([0x00, 0x0F, 0xFF])
        );
        assert_eq!(Colour::from_attribute("GGGGGG"), Colour::NOT_SET);
        assert_eq!(Colour::from_attribute("0xFF").rgb(), Some([0, 0, 0xFF]));
        assert_eq!(Colour::from_attribute("0x").rgb(), None);
        assert_eq!(Colour::from_attribute(" ff").rgb(), Some([0, 0, 0xFF]));
        assert_eq!(Colour::from_attribute("12 ").rgb(), None);
        assert_eq!(Colour::from_attribute("-1"), Colour::NOT_SET);
        // 0x1ABCDEF keeps its high byte 0x01: set, and written back as ABCDEF.
        assert_eq!(Colour::from_attribute("1ABCDEF"), Colour(0x01EF_CDAB));
        assert_eq!(
            Colour::from_attribute("1ABCDEF")
                .attribute_text()
                .as_deref(),
            Some("ABCDEF")
        );
        // Past LONG_MAX, strtol answers 0x7FFFFFFF.
        assert_eq!(Colour::from_attribute("FFFFFFFFF"), Colour(0x7FFF_FFFF));
    }

    #[test]
    fn sort_puts_search_result_last() {
        let mut descs = ["Search result", "b", "B", "a"];
        descs.sort_by(|l, r| by_desc(l, r));
        assert_eq!(descs, ["B", "a", "b", "Search result"]);
    }

    #[test]
    fn merge_stylers_returns_none_when_user_is_current() {
        let model =
            r#"<NotepadPlus modelDate="20260525"><LexerStyles/><GlobalStyles/></NotepadPlus>"#;
        let same =
            r#"<NotepadPlus modelDate="20260525"><LexerStyles/><GlobalStyles/></NotepadPlus>"#;
        let newer =
            r#"<NotepadPlus modelDate="20270101"><LexerStyles/><GlobalStyles/></NotepadPlus>"#;
        assert_eq!(merge_stylers_from_model(same, model).expect("same"), None);
        assert_eq!(merge_stylers_from_model(newer, model).expect("newer"), None);
    }

    #[test]
    fn merge_stylers_adds_missing_entries_and_preserves_formatting_and_customizations() {
        let model = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\r\n",
            "<NotepadPlus modelDate=\"20260525\">\r\n",
            "    <LexerStyles>\r\n",
            "        <LexerType name=\"cpp\" desc=\"C++\" ext=\"\">\r\n",
            "            <WordsStyle name=\"DEFAULT\" styleID=\"11\" fgColor=\"000000\" bgColor=\"FFFFFF\" fontName=\"\" fontStyle=\"0\" fontSize=\"\" />\r\n",
            "            <WordsStyle name=\"STRINGRAW\" styleID=\"20\" fgColor=\"808080\" bgColor=\"FFFFFF\" />\r\n",
            "        </LexerType>\r\n",
            "        <LexerType name=\"rust\" desc=\"Rust\" ext=\"\">\r\n",
            "            <WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"000000\" bgColor=\"FFFFFF\" />\r\n",
            "        </LexerType>\r\n",
            "        <LexerType name=\"searchResult\" desc=\"Search result\" ext=\"\">\r\n",
            "            <WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"000000\" bgColor=\"FFFFFF\" />\r\n",
            "        </LexerType>\r\n",
            "    </LexerStyles>\r\n",
            "    <GlobalStyles>\r\n",
            "        <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"000000\" bgColor=\"FFFFFF\" fontName=\"Courier New\" fontStyle=\"0\" fontSize=\"10\" />\r\n",
            "        <WidgetStyle name=\"Current line background colour\" styleID=\"0\" bgColor=\"E8E8FF\" />\r\n",
            "        <WidgetStyle name=\"Fold\" styleID=\"0\" fgColor=\"808080\" bgColor=\"F3F3F3\" />\r\n",
            "    </GlobalStyles>\r\n",
            "</NotepadPlus>\r\n",
        );

        let user = concat!(
            "\u{FEFF}<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n",
            "<!-- user comment -->\n",
            "<NotepadPlus modelDate='20240101'>\n",
            "  <LexerStyles>\n",
            "    <LexerType name='cpp' desc='C++' ext='cxx'>\n",
            "      <WordsStyle name='DEFAULT' styleID='11' fgColor='112233' fontName='' />\n",
            "    </LexerType>\n",
            "    <LexerType name='searchResult' desc='Search result' ext=''>\n",
            "      <WordsStyle name='DEFAULT' styleID='0' fgColor='000000' bgColor='FFFFFF' />\n",
            "    </LexerType>\n",
            "  </LexerStyles>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name='Default Style' styleID='32' fgColor='ABCDEF' bgColor='123456' />\n",
            "    <WidgetStyle name='Current line background colour' styleID='0' bgColor='FFEEDD' />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );

        let merged = merge_stylers_from_model(user, model)
            .expect("valid merge")
            .expect("merged output");

        // Preserves BOM, comment, user's single quotes, LF endings, custom fgColor, empty fontName, ext.
        assert!(merged.starts_with('\u{FEFF}'));
        assert!(merged.contains("<!-- user comment -->\n"));
        assert!(!merged.contains("\r\n"), "keeps user LF line endings");
        assert!(merged.contains("<NotepadPlus modelDate='20260525'>"));
        assert!(merged.contains("ext='cxx'"));
        assert!(merged.contains("fgColor='112233' fontName='' bgColor=\"FFFFFF\""));
        assert!(merged.contains("fgColor='ABCDEF' bgColor='123456'"));
        assert!(merged.contains("bgColor='FFEEDD'"));

        // Adds missing WordsStyle, WidgetStyle, and missing LexerType (re-indented to 2 spaces) before searchResult.
        assert!(merged.contains("<WordsStyle name=\"STRINGRAW\" styleID=\"20\""));
        assert!(merged.contains("<WidgetStyle name=\"Fold\" styleID=\"0\""));
        let rust_pos = merged
            .find("<LexerType name=\"rust\"")
            .expect("rust lexer added");
        let sr_pos = merged
            .find("<LexerType name='searchResult'")
            .expect("searchResult kept");
        assert!(rust_pos < sr_pos, "new lexer goes before searchResult");
        assert!(merged.contains("\n    <LexerType name=\"rust\""));
        assert!(merged.contains("\n      <WordsStyle name=\"DEFAULT\""));

        // Re-running merge on the merged output is a no-op.
        assert_eq!(
            merge_stylers_from_model(&merged, model).expect("idempotent"),
            None
        );

        // Resulting file parses cleanly.
        let parsed = StylersFile::parse(merged.as_bytes()).expect("parses");
        assert!(parsed.stylers.lexer("rust").is_some());
        assert!(parsed.stylers.widget("Fold").is_some());
    }

    #[test]
    fn merge_stylers_adds_model_date_when_absent_and_rejects_broken_xml() {
        let model =
            r#"<NotepadPlus modelDate="20260525"><LexerStyles/><GlobalStyles/></NotepadPlus>"#;
        let no_date = r#"<NotepadPlus><LexerStyles/><GlobalStyles/></NotepadPlus>"#;
        let merged = merge_stylers_from_model(no_date, model)
            .expect("merges when user has no modelDate")
            .expect("updated");
        assert!(merged.contains(r#"modelDate="20260525""#));

        assert!(
            merge_stylers_from_model("<NotepadPlus><LexerStyles/></NotepadPlus>", model).is_err()
        );
        assert!(merge_stylers_from_model("<NotNotepadPlus/>", model).is_err());
        assert!(merge_stylers_from_model("<NotepadPlus modelDate=\"20200101\">", model).is_err());
    }

    #[test]
    fn merge_stylers_bounds_large_indentation_without_oom_amplification() {
        let model = include_str!("../../tests/fixtures/npp/stylers.model.xml");
        let indent = " ".repeat(10_240);
        let user = format!(
            "<NotepadPlus modelDate=\"1\">\n{indent}<LexerStyles/>\n<GlobalStyles/>\n</NotepadPlus>\n"
        );
        let merged = merge_stylers_from_model(&user, model)
            .expect("merge succeeds")
            .expect("modelDate is older");
        assert!(
            merged.len() < 1_000_000,
            "merged output amplified to {} bytes",
            merged.len()
        );
        let parsed = StylersFile::parse(merged.as_bytes()).expect("merged XML parses cleanly");
        assert!(parsed.stylers.lexer("rust").is_some());
    }

    #[test]
    fn merge_stylers_decodes_xml_character_references_in_keys_and_model_date() {
        let model = concat!(
            "<NotepadPlus modelDate=\"20260525\">\n",
            "  <LexerStyles>\n",
            "    <LexerType name=\"rust\" desc=\"Rust\" ext=\"rs\">\n",
            "      <WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"000000\" bgColor=\"FFFFFF\" />\n",
            "      <WordsStyle name=\"COMMENT\" styleID=\"1\" fgColor=\"008000\" bgColor=\"FFFFFF\" />\n",
            "    </LexerType>\n",
            "  </LexerStyles>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"000000\" bgColor=\"FFFFFF\" fontName=\"Courier\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        let user = concat!(
            "<NotepadPlus modelDate=\"2020010&#49;\">\n",
            "  <LexerStyles>\n",
            "    <LexerType name=\"r&#117;st\" desc=\"Rust\" ext=\"rs\">\n",
            "      <WordsStyle name=\"DEFAULT\" styleID=\"&#48;\" fgColor=\"112233\" />\n",
            "    </LexerType>\n",
            "  </LexerStyles>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"&#x33;2\" fgColor=\"ABCDEF\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        let merged = merge_stylers_from_model(user, model)
            .expect("valid merge")
            .expect("older decoded modelDate triggers merge");
        assert!(
            merged.contains("<NotepadPlus modelDate=\"20260525\">"),
            "{merged}"
        );
        assert_eq!(
            merged.matches("<LexerType ").count(),
            1,
            "must merge into existing r&#117;st lexer instead of appending duplicate: {merged}"
        );
        assert!(
            merged.contains("fgColor=\"112233\" bgColor=\"FFFFFF\""),
            "{merged}"
        );
        assert!(
            merged.contains("<WordsStyle name=\"COMMENT\" styleID=\"1\""),
            "{merged}"
        );
        assert!(
            merged.contains("fgColor=\"ABCDEF\" bgColor=\"FFFFFF\""),
            "{merged}"
        );
    }

    #[test]
    fn merge_stylers_rejects_clone_exceeding_max_file_bytes() {
        let big_comment = "x".repeat(MAX_FILE_BYTES - 512);
        let user = format!(
            "<NotepadPlus modelDate=\"1\">\n<!-- {big_comment} -->\n<LexerStyles/>\n<GlobalStyles/>\n</NotepadPlus>\n"
        );
        let model_pad = "y".repeat(1024);
        let model = format!(
            "<NotepadPlus modelDate=\"20260525\">\n<LexerStyles>\n<LexerType name=\"rust\" desc=\"{model_pad}\" ext=\"\"/>\n</LexerStyles>\n<GlobalStyles/>\n</NotepadPlus>\n"
        );
        let err = merge_stylers_from_model(&user, &model).expect_err("must reject TooLarge");
        assert!(matches!(err, FormatError::TooLarge(_)), "{err:?}");
    }
}
