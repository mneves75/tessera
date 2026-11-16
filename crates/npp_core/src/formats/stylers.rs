//! `stylers.xml` and the themes (chapter `docs/spec/02-formats/stylers.md`).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::FormatError;
use super::langs::keyword_class;
use super::xml::Tree;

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
}
