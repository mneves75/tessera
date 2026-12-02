//! Notepad++ v8.9.9's XML files: `config.xml` ([`config`]), `langs.xml` ([`langs`]), `stylers.xml`
//! and the themes, which are styles files ([`stylers`]), `session.xml` ([`session`]) and
//! `shortcuts.xml` ([`shortcuts`]). Chapters `docs/spec/02-formats/config.md`, `langs.md`,
//! `stylers.md`, `session.md` and `shortcuts.md` own the rules.
//!
//! Each file type has a model (what Notepad++ reads into `NppParameters`) and a file (the model
//! plus the document tree it came from). For `langs.xml` and `stylers.xml` writing patches the
//! tree from the model and saves it, as Notepad++ does, so comments, unknown attributes and
//! elements the model does not hold survive. `session.xml` is written new from the model, as
//! Notepad++ does, with the unknown attributes and elements of the file it was read from.

pub mod config;
pub mod context_menu;
pub mod langs;
pub mod native_lang;
pub mod session;
pub mod shortcuts;
pub mod stylers;
pub(crate) mod xml;

use std::fmt;

/// Larger files are refused before parsing (Tessera deviation: Notepad++ reads any size). The
/// shipped files are under 600 KB; the bound leaves room for very long keyword lists.
pub const MAX_FILE_BYTES: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatError {
    /// The file is larger than its type's bound ([`MAX_FILE_BYTES`], or
    /// [`shortcuts::MAX_BYTES`]); the size is attached.
    TooLarge(usize),
    /// The bytes are not UTF-8.
    NotUtf8,
    /// The text is not well-formed XML, or has more nodes than the reader builds.
    Xml(String),
    /// Elements nest deeper than the reader parses (64 levels; the shipped files nest four).
    TooDeep,
    /// An element has more attributes than the reader parses, or the file has more in all.
    TooManyAttributes,
    /// There is no `<NotepadPlus>` root element (`NppXml::firstChildElement(doc, "NotepadPlus")`).
    WrongRoot,
    /// A value the writer would store but the reader could not read back; the field is named
    /// (`activeView` and `activeIndex` are read as `int`, `line` as a 64-bit signed integer).
    OutOfRange(&'static str),
    /// `<NotepadPlus>` has no `<Session>` child (`Parameters.cpp:3425-3427`).
    NoSession,
    /// A character reference names a surrogate or a value above U+10FFFF, which no Rust string
    /// holds; the byte offset of its `&` is attached (Tessera deviation: pugixml encodes the raw
    /// value, `pugixml.cpp:2595-2602`, `:1561-1602`).
    InvalidCharacterReference(usize),
    /// The file has more nodes than the reader builds (a million; the shipped files have about
    /// 4,000).
    TooManyNodes,
    /// The file declares more namespaces (`xmlns` and `xmlns:` attributes) than the reader parses:
    /// 1,024 in all; the shipped files declare none.
    TooManyNamespaceDeclarations,
    /// An element or attribute name uses a prefix no `xmlns:` declaration binds; the prefix is
    /// attached (Tessera deviation: pugixml stores names literally, `pugixml.cpp:3373-3401`).
    UndeclaredPrefix(String),
    /// A `shortcuts.xml` macro has more than [`shortcuts::MAX_MACRO_STEPS`] steps; its position
    /// among the `<Macro>` elements is attached.
    MacroTooLong(usize),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(size) => write!(f, "file of {size} bytes is too large"),
            Self::NotUtf8 => f.write_str("file is not UTF-8"),
            Self::Xml(message) => write!(f, "malformed XML: {message}"),
            Self::TooDeep => f.write_str("elements nest too deeply"),
            Self::TooManyAttributes => f.write_str("too many attributes"),
            Self::WrongRoot => f.write_str("no <NotepadPlus> root element"),
            Self::OutOfRange(field) => write!(f, "{field} is out of the reader's range"),
            Self::NoSession => f.write_str("no <Session> in <NotepadPlus>"),
            Self::InvalidCharacterReference(at) => {
                write!(
                    f,
                    "character reference at byte {at} names no Unicode scalar value"
                )
            }
            Self::TooManyNodes => f.write_str("too many nodes"),
            Self::TooManyNamespaceDeclarations => f.write_str("too many namespace declarations"),
            Self::UndeclaredPrefix(prefix) => {
                write!(f, "namespace prefix {prefix:?} is not declared")
            }
            Self::MacroTooLong(index) => write!(
                f,
                "macro {index} has more than {} steps",
                shortcuts::MAX_MACRO_STEPS
            ),
        }
    }
}

impl std::error::Error for FormatError {}

/// Notepad++'s `isInList` (`MISC/Common/Common.cpp:324-359`): `token` equals one of the words of
/// `list`, separated by spaces, ignoring case. A word of 64 or more UTF-16 units ends the search
/// with "not found", so only words before it can match.
///
/// `_wcsicmp` folds case through the C runtime's locale; Notepad++ runs in the "C" locale, where
/// only A–Z fold, and Tessera folds those only.
pub fn is_in_list(token: &str, list: &str) -> bool {
    const WORD_LEN: usize = 64;
    // Both are C strings upstream: a NUL ends them.
    let token: Vec<u16> = token.encode_utf16().take_while(|&u| u != 0).collect();
    let mut word: Vec<u16> = Vec::with_capacity(WORD_LEN);
    for unit in list.encode_utf16().take_while(|&u| u != 0).chain([0]) {
        if unit == u16::from(b' ') || unit == 0 {
            if !word.is_empty() {
                if equal_ignoring_ascii_case(&token, &word) {
                    return true;
                }
                word.clear();
            }
        } else {
            word.push(unit);
            if word.len() >= WORD_LEN {
                return false;
            }
        }
    }
    false
}

/// `_wcsicmp(a, b) == 0` in the "C" locale.
pub(crate) fn equal_ignoring_ascii_case(a: &[u16], b: &[u16]) -> bool {
    fn fold(unit: u16) -> u16 {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
            unit + 32
        } else {
            unit
        }
    }
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| fold(x) == fold(y))
}
