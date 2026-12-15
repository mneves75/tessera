//! The document tree Notepad++ keeps for `langs.xml` and `stylers.xml`, and its writer, also used
//! to build `session.xml`, which Notepad++ writes as a new document (`Parameters.cpp:4861-4930`).
//!
//! Notepad++ v8.9.9 never writes these files from its model: it loads them with pugixml 1.16
//! (`NppXml.h:20`, `:39-41`), patches the loaded tree (`Parameters.cpp:8847-8941`, `:8943-8981`)
//! and saves the tree (`NppXml.h:47-48`). [`Tree`] is that loaded tree, as pugixml builds it with
//! `parse_default | parse_comments | parse_declaration`, and [`Tree::to_bytes`] is
//! `xml_document::save_file` with a four-space indent, `format_indent` and
//! `format_save_file_text` (`pugixml.cpp:7906-7932`, `:4360-4451`).
//!
//! The tree is a flat arena, and building, writing and dropping it never recurse, so nesting depth
//! is bounded by memory, not by the stack.
//!
//! The writer and the value decoding follow pugixml 1.16, Copyright (c) 2006-2026 Arseny
//! Kapoulkine, under the MIT License (`PowerEditor/src/pugixml/LICENSE.md` at Notepad++ v8.9.9).

use super::FormatError;

/// pugixml's indent string in `NppXml::saveFile` (`NppXml.h:48`).
const INDENT: &str = "    ";

/// Element nesting roxmltree may parse: its parser recurses once per level
/// (`tokenizer.rs`, `parse_element` and `parse_content`), so deeper input would overflow the
/// stack: a debug build uses about 10 KB a level and overflows a 2 MB thread near 200. The shipped
/// files nest four levels (Tessera deviation: pugixml's parser does not recurse).
pub(crate) const MAX_DEPTH: usize = 64;

/// Attributes roxmltree may parse on one element: it compares each with every earlier one of the
/// element, so 100,000 cost about 5e9 comparisons. The shipped files have at most eight.
pub(crate) const MAX_ELEMENT_ATTRIBUTES: usize = 256;

/// The bounds that depend on the file type: attributes and nodes in the whole file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) attributes: usize,
    pub(crate) nodes: usize,
}

impl Limits {
    /// `langs.xml`, `stylers.xml` and the themes: the largest shipped file has 13,327 attributes
    /// and about 4,000 nodes.
    pub(crate) const FORMATS: Self = Self {
        attributes: 1_000_000,
        nodes: 1_000_000,
    };
}

/// Namespace declarations (`xmlns` and `xmlns:` attributes) in the whole file: roxmltree inserts
/// each distinct one into a sorted vector (`lib.rs:721-733`), which is quadratic in their number.
/// The shipped files declare none.
pub(crate) const MAX_NAMESPACE_DECLARATIONS: usize = 1_024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `<?xml …?>` with its attributes, kept by `parse_declaration`.
    Declaration(Vec<(String, String)>),
    Element {
        name: String,
        attributes: Vec<(String, String)>,
    },
    /// Character data. Whitespace-only runs are not kept (no `parse_ws_pcdata`).
    Text(String),
    /// A CDATA section, kept even when blank (`parse_cdata`, `pugixml.cpp:3172-3190`).
    Cdata(String),
    Comment(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) children: Vec<usize>,
}

/// How a file is loaded and saved. Notepad++ gives `shortcuts.xml` its own flags
/// (`NppXml.h:63-86`); every other file Tessera reads takes [`Flavor::Formats`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavor {
    /// `parse_default | parse_comments | parse_declaration`, saved with decimal control
    /// characters (`NppXml.h:39-48`).
    Formats,
    /// `loadFileShortcut`, `parse_cdata | parse_escapes | parse_comments | parse_declaration`
    /// (`NppXml.h:63-65`): no `parse_eol` and no `parse_wconv_attribute`, so text, CDATA,
    /// comments and attribute values keep their line ends and tabs as written. Saved by
    /// `saveFileShortcut` (`NppXml.h:67-86`): every comment's CR LF and CR become LF first, and
    /// `format_control_chars_in_hexadecimal` writes a control character as `&#x0D;`.
    Shortcuts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    /// The document node's children, in order.
    top: Vec<usize>,
    flavor: Flavor,
}

impl Tree {
    /// Parses `bytes` the way `NppXml::loadFile` does (`NppXml.h:39-41`): escapes and end-of-line
    /// normalization on, attribute whitespace to spaces, comments and the declaration kept,
    /// processing instructions and the document type dropped. A UTF-8 byte order mark is skipped.
    ///
    /// Tessera deviations, all of which make a file pugixml would accept an error: the text must be
    /// UTF-8, a DTD or an undeclared entity is refused, and there must be one root element.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        Self::parse_with(bytes, Limits::FORMATS)
    }

    /// [`Tree::parse`] with the attribute and node bounds of `limits`. Nodes roxmltree may build
    /// bound memory (Tessera deviation: pugixml has no limit); a whitespace run between elements
    /// counts as one.
    pub(crate) fn parse_with(bytes: &[u8], limits: Limits) -> Result<Self, FormatError> {
        Self::parse_flavored(bytes, limits, Flavor::Formats)
    }

    /// [`Tree::parse_with`] as `loadFileShortcut` reads (`NppXml.h:63-65`, [`Flavor::Shortcuts`]):
    /// values keep their line ends and tabs.
    pub(crate) fn parse_shortcuts(bytes: &[u8], limits: Limits) -> Result<Self, FormatError> {
        Self::parse_flavored(bytes, limits, Flavor::Shortcuts)
    }

    fn parse_flavored(bytes: &[u8], limits: Limits, flavor: Flavor) -> Result<Self, FormatError> {
        let eol = flavor == Flavor::Formats;
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        if bytes.len() > super::MAX_FILE_BYTES {
            return Err(FormatError::TooLarge(bytes.len()));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| FormatError::NotUtf8)?;
        prescan(text.as_bytes(), limits.attributes, MAX_DEPTH)?;
        let masked = mask(text);
        let options = roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: u32::try_from(limits.nodes).unwrap_or(u32::MAX),
            entity_resolver: None,
        };
        let document = roxmltree::Document::parse_with_options(&masked, options).map_err(
            |error| match error {
                // pugixml keeps such a name as written (`pugixml.cpp:3373-3401`); roxmltree
                // resolves every prefix (`parse.rs:1274-1284`). Tessera deviation, STYLE-READ-6.
                roxmltree::Error::UnknownNamespace(prefix, _) => {
                    FormatError::UndeclaredPrefix(prefix)
                }
                roxmltree::Error::NodesLimitReached => FormatError::TooManyNodes,
                error => FormatError::Xml(error.to_string()),
            },
        )?;

        let mut tree = Tree {
            nodes: Vec::new(),
            top: Vec::new(),
            flavor,
        };
        if let Some(attributes) = declaration(text)? {
            let index = tree.push(Kind::Declaration(attributes));
            tree.top.push(index);
        }

        // roxmltree's node id to the element it became; text and comments are never parents.
        let mut elements: Vec<Option<usize>> = vec![None; document.descendants().count()];
        for node in document.root().descendants() {
            let kind = match node.node_type() {
                roxmltree::NodeType::Root | roxmltree::NodeType::PI => continue,
                roxmltree::NodeType::Element => {
                    let (name, attributes) = start_tag(text, node.range().start, eol)?;
                    Kind::Element { name, attributes }
                }
                roxmltree::NodeType::Text => {
                    // roxmltree merges text and CDATA into one node; pugixml keeps each part.
                    let parent = node
                        .parent()
                        .and_then(|p| elements.get(p.id().get_usize()).copied().flatten());
                    // Each part is a node of its own, counted against the same limit.
                    let budget = limits.nodes.saturating_sub(tree.nodes.len());
                    for kind in text_run(text, node.range().start, budget, eol)? {
                        let index = tree.push(kind);
                        match parent {
                            Some(parent) => tree.nodes[parent].children.push(index),
                            None => tree.top.push(index),
                        }
                    }
                    continue;
                }
                // The comment's body from the file itself, not the masked copy; `parse_eol` turns
                // its CR LF and CR into LF (`strconv_comment`, `pugixml.cpp:2693`).
                roxmltree::NodeType::Comment => {
                    let range = node.range();
                    let body = &text[range.start + 4..range.end - 3];
                    Kind::Comment(if eol {
                        normalize_eol(body)
                    } else {
                        body.to_owned()
                    })
                }
            };
            // Elements and comments count too: CDATA sections roxmltree merged into one node
            // can fill the budget before them.
            if tree.nodes.len() >= limits.nodes {
                return Err(FormatError::TooManyNodes);
            }
            let is_element = matches!(kind, Kind::Element { .. });
            let index = tree.push(kind);
            let parent = node
                .parent()
                .and_then(|p| elements.get(p.id().get_usize()).copied().flatten());
            match parent {
                Some(parent) => tree.nodes[parent].children.push(index),
                None => tree.top.push(index),
            }
            if is_element && let Some(slot) = elements.get_mut(node.id().get_usize()) {
                *slot = Some(index);
            }
        }
        Ok(tree)
    }

    fn push(&mut self, kind: Kind) -> usize {
        self.nodes.push(Node {
            kind,
            children: Vec::new(),
        });
        self.nodes.len() - 1
    }

    /// A new document holding only `<?xml version="1.0" encoding="UTF-8"?>`
    /// (`NppXml::createNewDeclaration`, `NppXml.h:221-225`).
    pub(crate) fn with_declaration() -> Self {
        let mut tree = Self {
            nodes: Vec::new(),
            top: Vec::new(),
            flavor: Flavor::Formats,
        };
        let declaration = tree.push(Kind::Declaration(vec![
            ("version".into(), "1.0".into()),
            ("encoding".into(), "UTF-8".into()),
        ]));
        tree.top.push(declaration);
        tree
    }

    /// `append_child(name)`: a new element after the last child of `parent`, or at the end of the
    /// document when `parent` is `None`.
    pub(crate) fn append_element(&mut self, parent: Option<usize>, name: &str) -> usize {
        let element = self.push(Kind::Element {
            name: name.to_owned(),
            attributes: Vec::new(),
        });
        match parent {
            Some(parent) => self.nodes[parent].children.push(element),
            None => self.top.push(element),
        }
        element
    }

    /// `xml_node::remove_child(child)` (`NppXml::deleteChild`, `NppXml.h:251-257`): `child` is no
    /// longer one of `parent`'s children, or of the document's when `parent` is `None`.
    pub(crate) fn remove_child(&mut self, parent: Option<usize>, child: usize) {
        let children = match parent {
            Some(parent) => &mut self.nodes[parent].children,
            None => &mut self.top,
        };
        children.retain(|&c| c != child);
    }

    /// `NppXml::createChildText` (`NppXml.h:239-243`): a text child holding `value` after the last
    /// child of `element`.
    pub(crate) fn append_text(&mut self, element: usize, value: &str) {
        let text = self.push(Kind::Text(value.to_owned()));
        self.nodes[element].children.push(text);
    }

    /// The attributes of `element` in order; none for another kind of node.
    pub(crate) fn attributes(&self, element: usize) -> &[(String, String)] {
        match &self.nodes[element].kind {
            Kind::Element { attributes, .. } => attributes,
            _ => &[],
        }
    }

    /// Each node's parent element; `None` at the top of the document.
    pub(crate) fn parents(&self) -> Vec<Option<usize>> {
        let mut parents = vec![None; self.nodes.len()];
        for (index, node) in self.nodes.iter().enumerate() {
            for &child in &node.children {
                parents[child] = Some(index);
            }
        }
        parents
    }

    /// The number of nodes, of every kind; each node's index is below it.
    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    /// The child nodes of `element`, of every kind, in order.
    pub(crate) fn children(&self, element: usize) -> &[usize] {
        &self.nodes[element].children
    }

    /// `append_copy(node)`: a deep copy of `node` of `from` appended to `parent`, built without
    /// recursion; the copy's index.
    pub(crate) fn append_copy(&mut self, parent: usize, from: &Tree, node: usize) -> usize {
        let first = self.nodes.len();
        let mut pending = vec![(parent, node)];
        while let Some((parent, node)) = pending.pop() {
            let copy = self.push(from.nodes[node].kind.clone());
            self.nodes[parent].children.push(copy);
            // Reversed so that popping keeps document order.
            pending.extend(from.nodes[node].children.iter().rev().map(|&c| (copy, c)));
        }
        first
    }

    /// The document node's children, in order.
    pub(crate) fn top(&self) -> &[usize] {
        &self.top
    }

    /// Whether `index` is an element (not text, CDATA, a comment or the declaration).
    pub(crate) fn is_element(&self, index: usize) -> bool {
        matches!(self.nodes[index].kind, Kind::Element { .. })
    }

    /// Whether `index` is the `<?xml …?>` declaration.
    pub(crate) fn is_declaration(&self, index: usize) -> bool {
        matches!(self.nodes[index].kind, Kind::Declaration(_))
    }

    /// [`Tree::append_copy`] at the top of the document.
    pub(crate) fn append_top_copy(&mut self, from: &Tree, node: usize) {
        let holder = self.push(Kind::Text(String::new()));
        let copy = self.append_copy(holder, from, node);
        self.nodes[holder].children.clear();
        self.top.push(copy);
    }

    /// The first top-level element called `name` (`NppXml::firstChildElement(doc, name)`,
    /// `NppXml.h:126-131`).
    pub(crate) fn root_element(&self, name: &str) -> Option<usize> {
        self.top
            .iter()
            .copied()
            .find(|&i| self.element_name(i) == Some(name))
    }

    pub(crate) fn element_name(&self, index: usize) -> Option<&str> {
        match &self.nodes[index].kind {
            Kind::Element { name, .. } => Some(name),
            _ => None,
        }
    }

    /// The child elements of `parent` called `name`, in order (`firstChildElement` then
    /// `nextSiblingElement`).
    pub(crate) fn children_named<'a>(
        &'a self,
        parent: usize,
        name: &'a str,
    ) -> impl Iterator<Item = usize> + 'a {
        self.nodes[parent]
            .children
            .iter()
            .copied()
            .filter(move |&i| self.element_name(i) == Some(name))
    }

    pub(crate) fn first_child_named(&self, parent: usize, name: &str) -> Option<usize> {
        self.children_named(parent, name).next()
    }

    /// `xml_attribute::as_string(nullptr)`: the value, or `None` when the attribute is absent.
    pub(crate) fn attribute(&self, element: usize, name: &str) -> Option<&str> {
        match &self.nodes[element].kind {
            Kind::Element { attributes, .. } => attributes
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str()),
            _ => None,
        }
    }

    /// `NppXml::intAttribute` (`NppXml.h:185-187`): `default` when absent, otherwise pugixml's
    /// `get_value_int` (`pugixml.cpp:4624-4709`), so a present empty value is 0.
    pub(crate) fn int_attribute(&self, element: usize, name: &str, default: i32) -> i32 {
        self.attribute(element, name).map_or(default, pugi_int)
    }

    /// `xml_node::first_child().value()` (`NppXml.h:144-162`, `pugixml.cpp:5790-5795`): the
    /// value of the first child of any type, `""` for an element or no child at all.
    pub(crate) fn first_child_value(&self, element: usize) -> Option<&str> {
        let first = *self.nodes[element].children.first()?;
        Some(match &self.nodes[first].kind {
            Kind::Text(value) | Kind::Cdata(value) | Kind::Comment(value) => value,
            _ => "",
        })
    }

    /// `xml_node::ensure_attribute(name).set_value(value)` (`NppXml.h:205-215`,
    /// `pugixml.cpp:6273-6278`): replaced in place, or appended after the last attribute.
    pub(crate) fn set_attribute(&mut self, element: usize, name: &str, value: &str) {
        if let Kind::Element { attributes, .. } = &mut self.nodes[element].kind {
            match attributes.iter_mut().find(|(n, _)| n == name) {
                Some((_, v)) => value.clone_into(v),
                None => attributes.push((name.to_owned(), value.to_owned())),
            }
        }
    }

    /// `xml_node::remove_attribute` (`NppXml.h:217-219`).
    pub(crate) fn remove_attribute(&mut self, element: usize, name: &str) {
        if let Kind::Element { attributes, .. } = &mut self.nodes[element].kind
            && let Some(at) = attributes.iter().position(|(n, _)| n == name)
        {
            attributes.remove(at);
        }
    }

    /// The end of `writeStyle2Element` (`Parameters.cpp:9035-9043`): the last child's value is
    /// replaced (whatever its type), or a text child is appended when there is none.
    pub(crate) fn set_last_child_value(&mut self, element: usize, value: &str) {
        match self.nodes[element].children.last().copied() {
            Some(last) => match &mut self.nodes[last].kind {
                Kind::Text(v) | Kind::Cdata(v) | Kind::Comment(v) => value.clone_into(v),
                // `xml_node::set_value` refuses an element (`pugixml.cpp:6099-6104`).
                Kind::Element { .. } | Kind::Declaration(_) => {}
            },
            None => {
                let text = self.push(Kind::Text(value.to_owned()));
                self.nodes[element].children.push(text);
            }
        }
    }

    /// The file `xml_document::save_file(path, "    ", format_indent | format_save_file_text)`
    /// writes on Windows: `node_output` (`pugixml.cpp:4360-4451`), no byte order mark, the
    /// existing declaration or `<?xml version="1.0"?>` when there is none (`:7921-7926`), and every `\n` written as CR LF by the C runtime's
    /// text mode (`:7953`, mode `"w"`). Tessera writes the Windows bytes so that Notepad++ and
    /// Tessera produce the same file.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        const NEWLINE: u8 = 1;
        const INDENTED: u8 = 2;

        let mut out = String::new();
        // `has_declaration` looks before the first element (`pugixml.cpp:4453-4463`); without
        // one, `save` writes a declaration and a newline first (`:7921-7926`).
        let declared = self
            .top
            .iter()
            .map(|&i| &self.nodes[i].kind)
            .take_while(|kind| !matches!(kind, Kind::Element { .. }))
            .any(|kind| matches!(kind, Kind::Declaration(_)));
        if !declared {
            out.push_str("<?xml version=\"1.0\"?>\n");
        }
        let hex = self.flavor == Flavor::Shortcuts;
        let mut flags = INDENTED;
        let mut depth = 0usize;
        // Each level: the children being written, the next one, and the element that owns them.
        let mut stack: Vec<(&[usize], usize, Option<usize>)> = vec![(&self.top, 0, None)];
        while let Some((children, next, owner)) = stack.last_mut() {
            if *next == children.len() {
                let owner = *owner;
                stack.pop();
                if let Some(element) = owner {
                    depth -= 1;
                    if flags & NEWLINE != 0 {
                        out.push('\n');
                    }
                    if flags & INDENTED != 0 {
                        indent(&mut out, depth);
                    }
                    out.push_str("</");
                    out.push_str(self.element_name(element).unwrap_or(""));
                    out.push('>');
                    flags = NEWLINE | INDENTED;
                }
                continue;
            }
            let index = children[*next];
            *next += 1;
            let node = &self.nodes[index];
            match &node.kind {
                Kind::Text(value) => {
                    escape(&mut out, value, Context::Pcdata, hex);
                    flags = 0;
                    continue;
                }
                Kind::Cdata(value) => {
                    write_cdata(&mut out, value);
                    flags = 0;
                    continue;
                }
                _ => {}
            }
            if flags & NEWLINE != 0 {
                out.push('\n');
            }
            if flags & INDENTED != 0 {
                indent(&mut out, depth);
            }
            flags = NEWLINE | INDENTED;
            match &node.kind {
                Kind::Element { name, attributes } => {
                    out.push('<');
                    out.push_str(name);
                    write_attributes(&mut out, attributes, hex);
                    if self.output_empty(index) {
                        out.push_str(" />");
                    } else {
                        out.push('>');
                        depth += 1;
                        stack.push((&node.children, 0, Some(index)));
                    }
                }
                // `saveFileShortcut` normalizes each comment's line ends before saving
                // (`NppXml.h:70-82`); a [`Flavor::Formats`] comment already is.
                Kind::Comment(value) if hex => write_comment(&mut out, &normalize_eol(value)),
                Kind::Comment(value) => write_comment(&mut out, value),
                Kind::Declaration(attributes) => {
                    out.push_str("<?xml");
                    write_attributes(&mut out, attributes, hex);
                    out.push_str("?>");
                }
                Kind::Text(_) | Kind::Cdata(_) => {}
            }
        }
        if flags & NEWLINE != 0 {
            out.push('\n');
        }
        out.replace('\n', "\r\n").into_bytes()
    }

    /// `node_output_empty` (`pugixml.cpp:4219-4224`): no child, or one empty text child.
    fn output_empty(&self, element: usize) -> bool {
        match self.nodes[element].children.as_slice() {
            [] => true,
            [only] => matches!(&self.nodes[*only].kind, Kind::Text(v) if v.is_empty()),
            _ => false,
        }
    }
}

/// The copy of `text` roxmltree parses: what pugixml reads but XML 1.0 refuses, replaced by
/// something of the same length that roxmltree accepts, so that every offset still points into
/// `text`, from which every name and value is read. pugixml decodes a character reference to any
/// value (`strconv_escape`, `pugixml.cpp:2546-2602`) and Notepad++ writes control characters as
/// `&#NN;` (`:4061-4068`): the digits of a reference to a control character become a reference
/// to a tab, `&#01;` becoming `&#09;`. pugixml writes U+FFFE and U+FFFF raw (class 20,
/// `:1974`); each becomes U+FFFD, also three bytes in UTF-8. Mask non-scalars too so roxmltree can
/// validate structure. [`reference`] rejects them at the original byte offset in text and
/// attributes. Comments and CDATA keep their literal contents.
fn mask(text: &str) -> std::borrow::Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'&' if bytes.get(i + 1) == Some(&b'#') => {
                let hex = bytes.get(i + 2) == Some(&b'x');
                let start = i + 2 + usize::from(hex);
                let end = (start..bytes.len())
                    .find(|&j| {
                        !if hex {
                            bytes[j].is_ascii_hexdigit()
                        } else {
                            bytes[j].is_ascii_digit()
                        }
                    })
                    .unwrap_or(bytes.len());
                let value = u32::from_str_radix(&text[start..end], if hex { 16 } else { 10 });
                if end > start
                    && bytes.get(end) == Some(&b';')
                    && !value.ok().and_then(char::from_u32).is_some_and(is_xml_char)
                {
                    let out = out.get_or_insert_with(|| bytes.to_vec());
                    out[start..end].fill(b'0');
                    out[end - 1] = b'9';
                }
                i = end;
            }
            0xEF if matches!(bytes.get(i + 1..i + 3), Some([0xBF, 0xBE | 0xBF])) => {
                out.get_or_insert_with(|| bytes.to_vec())[i + 2] = 0xBD;
                i += 3;
            }
            _ => i += 1,
        }
    }
    match out {
        // Only ASCII digits and whole UTF-8 sequences were replaced.
        Some(out) => std::borrow::Cow::Owned(String::from_utf8(out).unwrap_or_default()),
        None => std::borrow::Cow::Borrowed(text),
    }
}

/// `Char` (XML 1.0 section 2.2) for a scalar value.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// A value as pugixml holds it, a C string: it ends at the first U+0000 (`as_string`, and the
/// writer's `while (*s)`, `pugixml.cpp:4020`).
fn c_str(mut value: String) -> String {
    if let Some(at) = value.find('\0') {
        value.truncate(at);
    }
    value
}

/// Applies the shared XML prescan with the standard total attribute limit.
pub(crate) fn check_bounds(text: &str, max_depth: usize) -> Result<(), FormatError> {
    prescan(text.as_bytes(), Limits::FORMATS.attributes, max_depth)
}

/// The bounds roxmltree needs, checked in one pass with no recursion: nesting depth
/// ([`MAX_DEPTH`]), attribute counts ([`MAX_ELEMENT_ATTRIBUTES`], `max_attributes`) and namespace
/// declarations ([`MAX_NAMESPACE_DECLARATIONS`]). Each count
/// is an upper bound on what roxmltree would build: every start tag it descends into and every
/// quoted value it reads is counted here (comments, processing instructions, CDATA and
/// declarations are skipped; a `>` inside a quoted attribute value does not end a tag).
fn prescan(text: &[u8], max_attributes: usize, max_depth: usize) -> Result<(), FormatError> {
    let mut total_attributes = 0usize;
    let mut namespaces = 0usize;
    let skip_to = |from: usize, end: &[u8]| {
        text[from..]
            .windows(end.len())
            .position(|w| w == end)
            .map_or(text.len(), |at| from + at + end.len())
    };
    let mut depth = 0usize;
    let mut i = 0;
    while let Some(at) = text[i..].iter().position(|&b| b == b'<') {
        i += at;
        let rest = &text[i..];
        if rest.starts_with(b"<!--") {
            i = skip_to(i + 4, b"-->");
        } else if rest.starts_with(b"<![CDATA[") {
            i = skip_to(i + 9, b"]]>");
        } else if rest.starts_with(b"<?") {
            i = skip_to(i + 2, b"?>");
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            i = skip_to(i + 2, b">");
        } else if rest.starts_with(b"<!") {
            i = skip_to(i + 2, b">");
        } else {
            // A start tag: find its `>` outside quotes.
            let mut j = i + 1;
            let mut quote = None;
            let mut attributes = 0usize;
            while j < text.len() {
                match (quote, text[j]) {
                    (None, b'"' | b'\'') => {
                        quote = Some(text[j]);
                        attributes += 1;
                    }
                    (Some(q), b) if b == q => quote = None,
                    // An attribute name starting `xmlns`, then `:`, `=` or a space.
                    (None, b'x')
                        if matches!(text[j - 1], b' ' | b'\t' | b'\r' | b'\n')
                            && text[j..].starts_with(b"xmlns")
                            && matches!(
                                text.get(j + 5),
                                Some(b':' | b'=' | b' ' | b'\t' | b'\r' | b'\n')
                            ) =>
                    {
                        namespaces += 1;
                        if namespaces > MAX_NAMESPACE_DECLARATIONS {
                            return Err(FormatError::TooManyNamespaceDeclarations);
                        }
                    }
                    (None, b'>') => break,
                    _ => {}
                }
                j += 1;
            }
            // Counted before the end is checked: roxmltree reads every attribute of a tag that
            // never ends before it reports the error.
            total_attributes += attributes;
            if attributes > MAX_ELEMENT_ATTRIBUTES || total_attributes > max_attributes {
                return Err(FormatError::TooManyAttributes);
            }
            if j >= text.len() {
                return Ok(());
            }
            if text[j - 1] != b'/' {
                depth += 1;
                if depth > max_depth {
                    return Err(FormatError::TooDeep);
                }
            }
            i = j + 1;
        }
        if i >= text.len() {
            break;
        }
    }
    Ok(())
}

/// The qualified name and the attributes of the start tag at `at`, as written: pugixml keeps
/// names literally and `xmlns` declarations as attributes (`pugixml.cpp:4196-4215`,
/// `:4229-4232`), where roxmltree resolves prefixes and drops declarations. roxmltree has already
/// checked the tag, so it is well-formed.
fn start_tag(
    text: &str,
    at: usize,
    eol: bool,
) -> Result<(String, Vec<(String, String)>), FormatError> {
    let bytes = text.as_bytes();
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let name_end = |from: usize| {
        (from..bytes.len())
            .find(|&i| is_space(bytes[i]) || matches!(bytes[i], b'/' | b'>' | b'='))
            .unwrap_or(bytes.len())
    };
    let mut i = at + 1;
    let end = name_end(i);
    let name = text[i..end].to_owned();
    i = end;
    let mut attributes = Vec::new();
    loop {
        while i < bytes.len() && is_space(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() || matches!(bytes[i], b'/' | b'>') {
            break;
        }
        let end = name_end(i);
        let attribute = text[i..end].to_owned();
        i = end;
        while i < bytes.len() && (is_space(bytes[i]) || bytes[i] == b'=') {
            i += 1;
        }
        let Some(&quote) = bytes.get(i) else { break };
        let close = text[i + 1..]
            .find(char::from(quote))
            .map_or(text.len(), |n| i + 1 + n);
        attributes.push((attribute, attribute_value(&text[i + 1..close], i + 1, eol)?));
        i = close + 1;
    }
    Ok((name, attributes))
}

/// An attribute's raw text as pugixml's `strconv_attribute` reads it with `parse_escapes |
/// parse_wconv_attribute | parse_eol`: CR LF, CR, LF and tab become one space each, and
/// references are decoded after that, so `&#10;` stays a line feed. `at` is the offset of `raw` in
/// the file. Without `eol` (`loadFileShortcut`, neither `parse_wconv_attribute` nor `parse_eol`)
/// only the references are decoded.
fn attribute_value(raw: &str, at: usize, eol: bool) -> Result<String, FormatError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(c) = rest.chars().next() {
        match c {
            '\r' | '\n' | '\t' if !eol => {
                out.push(c);
                rest = &rest[1..];
            }
            '\r' => {
                out.push(' ');
                rest = rest.strip_prefix("\r\n").unwrap_or(&rest[1..]);
            }
            '\n' | '\t' => {
                out.push(' ');
                rest = &rest[1..];
            }
            '&' => rest = reference(rest, &mut out, at + raw.len() - rest.len())?,
            c => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    Ok(c_str(out))
}

/// Character data between tags with `parse_escapes | parse_eol` (`strconv_pcdata`): CR LF and
/// CR become LF, references are decoded. `at` is the offset of `raw` in the file. Without `eol`
/// only the references are decoded.
fn pcdata_value(raw: &str, at: usize, eol: bool) -> Result<String, FormatError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(c) = rest.chars().next() {
        match c {
            '\r' if eol => {
                out.push('\n');
                rest = rest.strip_prefix("\r\n").unwrap_or(&rest[1..]);
            }
            '&' => rest = reference(rest, &mut out, at + raw.len() - rest.len())?,
            c => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    Ok(c_str(out))
}

/// The run of character data and CDATA sections starting at `at`, which roxmltree reports as one
/// merged text node, split as pugixml's parser splits it: a CDATA section is a node of its own
/// (EOL-normalized, `strconv_cdata`), and character data between sections is a text node unless
/// its raw text is only spaces, tabs, CR and LF (no `parse_ws_pcdata`). More than `budget`
/// parts is [`FormatError::TooManyNodes`]. Without `eol` CDATA keeps its line ends.
fn text_run(text: &str, mut at: usize, budget: usize, eol: bool) -> Result<Vec<Kind>, FormatError> {
    const OPEN: &str = "<![CDATA[";
    let mut kinds = Vec::new();
    while at < text.len() {
        if kinds.len() > budget {
            return Err(FormatError::TooManyNodes);
        }
        let rest = &text[at..];
        if let Some(body) = rest.strip_prefix(OPEN) {
            let end = body.find("]]>").unwrap_or(body.len());
            let body = &body[..end];
            kinds.push(Kind::Cdata(if eol {
                normalize_eol(body)
            } else {
                body.to_owned()
            }));
            at += OPEN.len() + end + 3;
        } else if rest.starts_with('<') {
            break;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let raw = &rest[..end];
            if !raw
                .bytes()
                .all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
            {
                kinds.push(Kind::Text(pcdata_value(raw, at, eol)?));
            }
            at += end;
        }
    }
    if kinds.len() > budget {
        return Err(FormatError::TooManyNodes);
    }
    Ok(kinds)
}

/// Decodes the reference at the start of `rest`, the `&` at byte `at` of the file, into `out`
/// and returns what follows it. Without a DTD (refused before parsing) roxmltree accepts only the
/// five predefined entities and character references, so nothing else reaches here.
///
/// A character reference to a surrogate or past U+10FFFF is refused.
/// pugixml encodes the raw value (`pugixml.cpp:2595-2602`,
/// `:1561-1602`), which a Rust string cannot hold (Tessera deviation).
fn reference<'a>(rest: &'a str, out: &mut String, at: usize) -> Result<&'a str, FormatError> {
    let Some(end) = rest.find(';') else {
        out.push('&');
        return Ok(&rest[1..]);
    };
    let body = &rest[1..end];
    let decoded = match body {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => match body
            .strip_prefix("#x")
            .map(|hex| u32::from_str_radix(hex, 16))
            .or_else(|| body.strip_prefix('#').map(str::parse::<u32>))
        {
            Some(value) => Some(
                value
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or(FormatError::InvalidCharacterReference(at))?,
            ),
            None => None,
        },
    };
    Ok(match decoded {
        Some(c) => {
            out.push(c);
            &rest[end + 1..]
        }
        None => {
            out.push('&');
            &rest[1..]
        }
    })
}

/// The attributes of `<?xml …?>`, read from the text itself because roxmltree does not keep the
/// declaration. pugixml recognizes it only at the start of the document, as `<?xml` followed by
/// a space character (the parser's `<?xml` branch, `pugixml.cpp:3258-3269`).
fn declaration(text: &str) -> Result<Option<Vec<(String, String)>>, FormatError> {
    let Some(rest) = text.strip_prefix("<?xml") else {
        return Ok(None);
    };
    if !rest.starts_with([' ', '\t', '\r', '\n']) {
        return Ok(None);
    }
    let Some(end) = rest.find("?>") else {
        return Err(FormatError::Xml("unterminated XML declaration".into()));
    };
    let element = format!("<d{}/>", &rest[..end]);
    let parsed = roxmltree::Document::parse(&element)
        .map_err(|error| FormatError::Xml(format!("XML declaration: {error}")))?;
    Ok(Some(
        parsed
            .root_element()
            .attributes()
            .map(|a| (a.name().to_owned(), a.value().to_owned()))
            .collect(),
    ))
}

/// `NppXml::normalizeEOL` (`NppXml.h:283-305`), also what `parse_eol` does: CR LF and CR become
/// LF.
fn normalize_eol(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

/// `text_output_cdata` (`pugixml.cpp:4083-4103`): a `]]>` in the value closes the section after
/// `]]` and opens another for `>`.
fn write_cdata(out: &mut String, value: &str) {
    let mut rest = value;
    loop {
        out.push_str("<![CDATA[");
        match rest.find("]]>") {
            Some(at) => {
                out.push_str(&rest[..at + 2]);
                out.push_str("]]>");
                rest = &rest[at + 2..];
            }
            None => {
                out.push_str(rest);
                out.push_str("]]>");
                return;
            }
        }
    }
}

/// `node_output_attributes` (`pugixml.cpp:4191-4217`): ` name="value"` for each, in order.
fn write_attributes(out: &mut String, attributes: &[(String, String)], hex: bool) {
    for (name, value) in attributes {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        escape(out, value, Context::Attribute, hex);
        out.push('"');
    }
}

/// `node_output_comment` (`pugixml.cpp:4145-4168`): a `-` followed by `-` or by the end becomes
/// `- `, since `--` cannot appear in a comment.
fn write_comment(out: &mut String, value: &str) {
    out.push_str("<!--");
    let bytes = value.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'-' && bytes.get(i + 1).is_none_or(|&n| n == b'-') {
            out.push_str(&value[start..i]);
            out.push_str("- ");
            start = i + 1;
        }
    }
    out.push_str(&value[start..]);
    out.push_str("-->");
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Pcdata,
    Attribute,
}

/// `text_output_escaped` (`pugixml.cpp:4018-4073`) with the `chartypex_table` classes
/// (`:1953-1975`). Character data escapes `&`, `<`, `>` and control characters other than tab,
/// LF and CR; attributes escape `&`, `<`, `"` and every control character (`>` and `'` stay).
/// A control character is written as two decimal digits, `&#09;` (Notepad++'s change to pugixml,
/// `:4065-4068`), or with `hex` (`format_control_chars_in_hexadecimal`) as `&#x09;`, two
/// upper-case hexadecimal digits (`:4069`).
fn escape(out: &mut String, value: &str, context: Context, hex: bool) {
    for c in value.chars().take_while(|&c| c != '\0') {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' if context == Context::Pcdata => out.push_str("&gt;"),
            '"' if context == Context::Attribute => out.push_str("&quot;"),
            '\t' | '\n' | '\r' if context == Context::Pcdata => out.push(c),
            c if (c as u32) < 32 && hex => {
                const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
                let code = c as usize;
                out.push_str("&#x");
                out.push(char::from(DIGITS[code >> 4]));
                out.push(char::from(DIGITS[code & 0xF]));
                out.push(';');
            }
            c if (c as u32) < 32 => {
                let code = c as u32;
                out.push_str("&#");
                out.push(char::from(b'0' + (code / 10) as u8));
                out.push(char::from(b'0' + (code % 10) as u8));
                out.push(';');
            }
            c => out.push(c),
        }
    }
}

/// pugixml's `string_to_integer<U>` (`pugixml.cpp:4624-4704`) for an unsigned `U` of `bits`
/// (32 or 64) bits, with `U` arithmetic wrapping as in C: leading spaces, a sign, decimal or `0x`
/// hexadecimal digits up to the first other character, and overflow judged by the digit count.
/// `min_magnitude` is `0 - minv`; the result is `U`'s bits.
fn string_to_integer(value: &str, bits: u32, min_magnitude: u64, max: u64) -> u64 {
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    };
    let bytes = value.as_bytes();
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    let negative = at(i) == b'-';
    if matches!(at(i), b'+' | b'-') {
        i += 1;
    }
    let mut result: u64 = 0;
    let overflow = if at(i) == b'0' && at(i + 1) | b' ' == b'x' {
        i += 2;
        while at(i) == b'0' {
            i += 1;
        }
        let start = i;
        while let Some(digit) = char::from(at(i)).to_digit(16) {
            result = result.wrapping_mul(16).wrapping_add(u64::from(digit)) & mask;
            i += 1;
        }
        i - start > bits as usize / 4
    } else {
        while at(i) == b'0' {
            i += 1;
        }
        let start = i;
        while at(i).is_ascii_digit() {
            result = result
                .wrapping_mul(10)
                .wrapping_add(u64::from(at(i) - b'0'))
                & mask;
            i += 1;
        }
        let digits = i - start;
        let (max_digits, max_lead) = if bits == 64 { (20, b'1') } else { (10, b'4') };
        let high_bit = result >> (bits - 1) != 0;
        digits >= max_digits
            && !(digits == max_digits
                && (at(start) < max_lead || (at(start) == max_lead && high_bit)))
    };
    let min = min_magnitude.wrapping_neg() & mask;
    if negative {
        if overflow || result > min_magnitude {
            min
        } else {
            result.wrapping_neg() & mask
        }
    } else if overflow || result > max {
        max
    } else {
        result
    }
}

/// pugixml's `get_value_int` (`pugixml.cpp:4706-4709`), saturating at the `int` range; no digits
/// give 0.
pub(crate) fn pugi_int(value: &str) -> i32 {
    string_to_integer(value, 32, 1 << 31, i32::MAX as u64) as u32 as i32
}

/// pugixml's `get_value_uint` (`pugixml.cpp:4711-4714`): saturating at `unsigned int`, a negative
/// value is 0.
pub(crate) fn pugi_uint(value: &str) -> u32 {
    string_to_integer(value, 32, 0, u64::from(u32::MAX)) as u32
}

/// pugixml's `get_value_llong` (`pugixml.cpp:4762-4765`).
pub(crate) fn pugi_llong(value: &str) -> i64 {
    string_to_integer(value, 64, 1 << 63, i64::MAX as u64) as i64
}

/// pugixml's `get_value_ullong` (`pugixml.cpp:4767-4770`): a negative value is 0, since `minv` is 0.
pub(crate) fn pugi_ullong(value: &str) -> u64 {
    string_to_integer(value, 64, 0, u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(input: &str) -> String {
        let tree = Tree::parse(input.as_bytes()).expect("parses");
        String::from_utf8(tree.to_bytes()).expect("UTF-8")
    }

    /// Expected text derived by hand from `node_output` and `text_output_escaped`.
    #[test]
    fn writer_follows_pugixml_layout() {
        let input = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n\n<R a=\"x&gt;y&apos;z&quot;&amp;&#9;\">\n   <!-- c-d -->\n  <E/>\n  <K n=\"1\"></K>\n  <T>a &lt; b &gt; c\tq&apos;</T>\n  <P><Q/></P>\n</R>\n";
        let expected = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<R a=\"x>y'z&quot;&amp;&#09;\">\r\n    <!-- c-d -->\r\n    <E />\r\n    <K n=\"1\" />\r\n    <T>a &lt; b &gt; c\tq'</T>\r\n    <P>\r\n        <Q />\r\n    </P>\r\n</R>\r\n";
        assert_eq!(written(input), expected);
    }

    /// A comment value set by `writeStyle2Element` may hold `--`, which XML cannot read back.
    #[test]
    fn comment_dashes_are_split() {
        let mut out = String::new();
        write_comment(&mut out, " c--d-");
        assert_eq!(out, "<!-- c- -d- -->");
    }

    /// pugixml keeps names as written and `xmlns` declarations as attributes
    /// (`node_output_attributes`, `pugixml.cpp:4196-4215`; `node_output_start`, `:4229-4232`).
    #[test]
    fn qualified_names_and_namespace_declarations_are_kept() {
        assert_eq!(
            written(
                "<NotepadPlus xmlns:x=\"urn:x\" keep=\"a\" x:keep=\"b\" xmlns=\"urn:d\"><x:E x:a=\"1\"/></NotepadPlus>"
            ),
            "<?xml version=\"1.0\"?>\r\n<NotepadPlus xmlns:x=\"urn:x\" keep=\"a\" x:keep=\"b\" xmlns=\"urn:d\">\r\n    <x:E x:a=\"1\" />\r\n</NotepadPlus>\r\n"
        );
        let tree = Tree::parse(b"<NotepadPlus xmlns:x=\"urn:x\" keep=\"a\" x:keep=\"b\"/>")
            .expect("parses");
        let root = tree.root_element("NotepadPlus").expect("root");
        assert_eq!(tree.attribute(root, "keep"), Some("a"));
        assert_eq!(tree.attribute(root, "x:keep"), Some("b"));
    }

    #[test]
    fn cdata_end_is_split() {
        let mut out = String::new();
        write_cdata(&mut out, "a]]>b");
        assert_eq!(out, "<![CDATA[a]]]]><![CDATA[>b]]>");
    }

    #[test]
    fn mixed_text_and_elements_are_not_reindented() {
        // After a text node pugixml writes neither a newline nor an indent (indent_flags = 0).
        assert_eq!(
            written("<R><A>t<B/>u</A></R>"),
            "<?xml version=\"1.0\"?>\r\n<R>\r\n    <A>t<B />u</A>\r\n</R>\r\n"
        );
    }

    #[test]
    fn pugi_int_matches_get_value_int() {
        assert_eq!(pugi_int(""), 0);
        assert_eq!(pugi_int("  12x"), 12);
        assert_eq!(pugi_int("-7"), -7);
        assert_eq!(pugi_int("0x1F"), 31);
        assert_eq!(pugi_int("abc"), 0);
        assert_eq!(pugi_int("99999999999"), i32::MAX);
        assert_eq!(pugi_int("-99999999999"), i32::MIN);
        assert_eq!(pugi_int("-2147483648"), i32::MIN);
        assert_eq!(pugi_int("2147483647"), i32::MAX);
        assert_eq!(pugi_int("4294967297"), i32::MAX);
        assert_eq!(pugi_int("0x80000000"), i32::MAX);
        assert_eq!(pugi_int("-0x7fffffff"), -i32::MAX);
    }

    /// `get_value_llong` and `get_value_ullong`: the overflow rule counts digits after leading
    /// zeros (`pugixml.cpp:4666-4690`).
    #[test]
    fn pugi_64_bit_values_match_pugixml() {
        assert_eq!(pugi_llong("9223372036854775807"), i64::MAX);
        assert_eq!(pugi_llong("9223372036854775808"), i64::MAX);
        assert_eq!(pugi_llong("-9223372036854775808"), i64::MIN);
        assert_eq!(pugi_llong("-9223372036854775809"), i64::MIN);
        assert_eq!(pugi_llong("000000000000000000000012"), 12);
        assert_eq!(pugi_llong("-1"), -1);
        assert_eq!(pugi_ullong("18446744073709551615"), u64::MAX);
        assert_eq!(pugi_ullong("18446744073709551616"), u64::MAX);
        assert_eq!(pugi_ullong("99999999999999999999"), u64::MAX);
        assert_eq!(pugi_ullong("0x1FFFFFFFFFFFFFFFF"), u64::MAX);
        assert_eq!(pugi_ullong("-1"), 0);
        assert_eq!(pugi_ullong(" +4294967296"), 1 << 32);
    }
}

#[cfg(test)]
mod shared_bounds_tests {
    use super::*;

    #[test]
    fn udl_function_list_and_projects_reject_excess_attributes() {
        use std::fmt::Write as _;

        let mut attrs = String::new();
        for index in 0..MAX_ELEMENT_ATTRIBUTES {
            write!(attrs, r#" a{index}="x""#).expect("write to String");
        }
        let udl = |attrs: &str| {
            format!(r#"<NotepadPlus><UserLang name="Example"{attrs}/></NotepadPlus>"#)
        };
        let rule = |attrs: &str| {
            format!(
                r#"<NotepadPlus><functionList><parser id="x"{attrs}/></functionList></NotepadPlus>"#
            )
        };
        let project =
            |attrs: &str| format!(r#"<NotepadPlus><Project name="Example"{attrs}/></NotepadPlus>"#);

        assert!(crate::udl::read(udl("").as_bytes(), 0).is_some());
        assert!(crate::function_list::parse_rules(&rule("")).is_some());
        assert!(crate::project::parse(&project(""), "/tmp/ex.workspace").is_some());
        assert!(crate::udl::read(udl(&attrs).as_bytes(), 0).is_none());
        assert!(crate::function_list::parse_rules(&rule(&attrs)).is_none());
        assert!(crate::project::parse(&project(&attrs), "/tmp/ex.workspace").is_none());
        let cancelled = std::sync::atomic::AtomicBool::new(true);
        assert!(
            crate::function_list::parse_rules_with_cancel(&rule(""), Some(&cancelled)).is_none()
        );
    }
}
