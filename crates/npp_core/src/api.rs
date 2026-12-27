//! `autoCompletion/<language>.xml`: keyword completion and function call tips (EDIT-AC-1,
//! docs/spec/03-editing.md).
//!
//! Ports of `AutoCompletion::setLanguage` (`AutoCompletion.cpp:1101-1234`, the file and its
//! `Environment`), `showAutoComplete` and `getWordArray` (`:308-457`, `:469-532`, the list),
//! and `FunctionCallTip`'s `getCursorFunction`, `loadFunction`, `showCalltip` and the overload
//! arrows (`FunctionCallTip.cpp:137-300`, `:305-383`, `:385-451`, `:108-125`) at v8.9.9.
//!
//! Notepad++ loads the file with pugixml (`NppXml.h:39-41`); this reads it with roxmltree, which
//! is stricter. A duplicate attribute or an undefined entity makes the file malformed here, while
//! pugixml takes it. Case folding is ASCII only, where Notepad++ folds with the system locale.

use std::collections::HashSet;
use std::ops::Range;

use crate::charclass::{self, CharClass};

/// `FUNC_IMG_ID` and `BOX_IMG_ID` (`AutoCompletion.cpp:46`, `:163`): the icon after `\x1E`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Image {
    /// A `KeyWord` with `func="yes"`.
    Function,
    /// Any other `KeyWord`.
    Keyword,
}

impl Image {
    fn suffix(self) -> &'static [u8] {
        match self {
            Image::Function => b"\x1e1000",
            Image::Keyword => b"\x1e1001",
        }
    }
}

/// A `KeyWord`'s `func` attribute, as `loadFunction` reads it (`FunctionCallTip.cpp:327-341`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    /// No attribute: the call-tip search goes on to the next keyword of that name.
    Absent,
    /// `func="yes"`.
    Yes,
    /// Any other value: the call-tip search stops with no tip.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overload {
    pub ret_val: String,
    pub descr: String,
    /// The `Param` names, skipping a `Param` with no `name`.
    pub params: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyWord {
    pub name: String,
    pub func: Func,
    /// The `Overload`s that have a `retVal`; the others are skipped (`:349-351`).
    pub overloads: Vec<Overload>,
}

/// A parsed `autoCompletion` file: its `Environment` and keywords.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Api {
    pub ignore_case: bool,
    pub start_func: u8,
    pub stop_func: u8,
    pub param_separator: u8,
    pub terminal: u8,
    pub additional_word_chars: Vec<u8>,
    /// File order, which the call tip searches; a `KeyWord` with no `name` is left out.
    pub keywords: Vec<KeyWord>,
    /// `_keyWordArray`: the non-empty names in Notepad++'s sorted order, duplicates kept.
    sorted: Vec<Completion>,
    /// `_keyWordMaxLen`.
    max_len: usize,
    names: HashSet<(String, Image)>,
}

/// One completion-list entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Completion {
    pub word: String,
    /// `None` for a document word that is not a keyword.
    pub image: Option<Image>,
}

impl Completion {
    /// The bytes Notepad++ sorts and compares: the word, then `\x1E` and the image id.
    fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.word
            .bytes()
            .chain(self.image.map_or(&[][..], Image::suffix).iter().copied())
    }
}

/// Tessera's resource limits, which Notepad++ does not have: the largest file read (the largest
/// shipped one, autoit.xml, is 0.7 MiB) and the deepest element nesting (shipped files nest 5).
pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_DEPTH: usize = 64;

/// Parses an `autoCompletion` file. `None` is a file Notepad++ does not use: unreadable XML,
/// or no `NotepadPlus/AutoComplete/KeyWord` (`AutoCompletion.cpp:1119-1139`). Tessera also
/// refuses one over [`MAX_FILE_BYTES`] or nested deeper than [`MAX_DEPTH`].
pub fn parse(bytes: &[u8]) -> Option<Api> {
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    let text = decode(bytes);
    // roxmltree recurses with the nesting, so the depth and attribute bounds are checked first.
    if nesting(&text)? > MAX_DEPTH {
        return None;
    }
    crate::formats::xml::check_bounds(&text, MAX_DEPTH).ok()?;
    let doc = roxmltree::Document::parse(&text).ok()?;
    let auto = child(child(doc.root(), "NotepadPlus")?, "AutoComplete")?;
    child(auto, "KeyWord")?;

    // Defaults and `Environment` (`:1141-1176`): a value counts by its first byte.
    let mut api = Api {
        ignore_case: true,
        start_func: b'(',
        stop_func: b')',
        param_separator: b',',
        terminal: b';',
        additional_word_chars: Vec::new(),
        keywords: Vec::new(),
        sorted: Vec::new(),
        max_len: 0,
        names: HashSet::new(),
    };
    if let Some(env) = child(auto, "Environment") {
        let first = |name| env.attribute(name).and_then(|v: &str| v.bytes().next());
        if env.attribute("ignoreCase") == Some("no") {
            api.ignore_case = false;
        }
        api.start_func = first("startFunc").unwrap_or(api.start_func);
        api.stop_func = first("stopFunc").unwrap_or(api.stop_func);
        api.param_separator = first("paramSeparator").unwrap_or(api.param_separator);
        api.terminal = first("terminal").unwrap_or(api.terminal);
        if let Some(chars) = env.attribute("additionalWordChar") {
            api.additional_word_chars = chars.as_bytes().to_vec();
        }
    }

    for node in auto
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("KeyWord"))
    {
        let Some(name) = node.attribute("name") else {
            continue;
        };
        let func = match node.attribute("func") {
            None => Func::Absent,
            Some("yes") => Func::Yes,
            Some(_) => Func::Other,
        };
        let overloads = node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("Overload"))
            .filter_map(|o| {
                Some(Overload {
                    ret_val: o.attribute("retVal")?.to_owned(),
                    descr: o.attribute("descr").unwrap_or_default().to_owned(),
                    params: o
                        .children()
                        .filter(|p| p.is_element() && p.has_tag_name("Param"))
                        .filter_map(|p| p.attribute("name").map(str::to_owned))
                        .collect(),
                })
            })
            .collect();
        if !name.is_empty() {
            let image = if func == Func::Yes {
                Image::Function
            } else {
                Image::Keyword
            };
            api.sorted.push(Completion {
                word: name.to_owned(),
                image: Some(image),
            });
            api.names.insert((name.to_owned(), image));
            api.max_len = api.max_len.max(name.len());
        }
        api.keywords.push(KeyWord {
            name: name.to_owned(),
            func,
            overloads,
        });
    }
    sort(&mut api.sorted, api.ignore_case);
    Some(api)
}

/// The deepest element nesting of `text`, skipping comments, CDATA, processing instructions,
/// declarations and quoted attribute values. `None` when one of them is left open.
pub(crate) fn nesting(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut depth, mut deepest, mut i) = (0_usize, 0_usize, 0);
    let skip_to = |from: usize, end: &[u8]| -> Option<usize> {
        let at = bytes[from..].windows(end.len()).position(|w| w == end)?;
        Some(from + at + end.len())
    };
    while let Some(at) = bytes[i..].iter().position(|&b| b == b'<') {
        i += at;
        let rest = &bytes[i..];
        if rest.starts_with(b"<!--") {
            i = skip_to(i + 4, b"-->")?;
        } else if rest.starts_with(b"<![CDATA[") {
            i = skip_to(i + 9, b"]]>")?;
        } else if rest.starts_with(b"<?") {
            i = skip_to(i + 2, b"?>")?;
        } else if rest.starts_with(b"<!") {
            i = skip_to(i + 2, b">")?;
        } else {
            let closing = rest.get(1) == Some(&b'/');
            let mut j = i + 1;
            let mut quote = None;
            while j < bytes.len() {
                match (quote, bytes[j]) {
                    (Some(q), b) if b == q => quote = None,
                    (None, b'"' | b'\'') => quote = Some(bytes[j]),
                    (None, b'>') => break,
                    _ => {}
                }
                j += 1;
            }
            if j == bytes.len() {
                return None;
            }
            if closing {
                depth = depth.saturating_sub(1);
            } else {
                // A self-closing element is as deep as an open one; it just does not stay open.
                deepest = deepest.max(depth + 1);
                if bytes[j - 1] != b'/' {
                    depth += 1;
                }
            }
            i = j + 1;
        }
    }
    Some(deepest)
}

/// pugixml's `first_child_element(name)`.
pub(crate) fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children()
        .find(|n| n.is_element() && n.has_tag_name(name))
}

/// pugixml's `guess_buffer_encoding` (`pugixml.cpp:2064-2117`): a UTF-32 or UTF-16 BOM or the
/// zero bytes around an opening `<`, else a declared ISO-8859-1 or Latin1, else UTF-8. A BOM is
/// dropped. Invalid sequences become U+FFFD, where pugixml passes the bytes on.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let utf16 = |be: bool| {
        let units = bytes.as_chunks::<2>().0.iter().map(|&c| {
            if be {
                u16::from_be_bytes(c)
            } else {
                u16::from_le_bytes(c)
            }
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{fffd}'))
            .collect::<String>()
    };
    let utf32 = |be: bool| {
        let units = bytes.as_chunks::<4>().0.iter().map(|&c| {
            if be {
                u32::from_be_bytes(c)
            } else {
                u32::from_le_bytes(c)
            }
        });
        units
            .map(|u| char::from_u32(u).unwrap_or('\u{fffd}'))
            .collect::<String>()
    };
    let text = match *bytes {
        [_, _, _] | [_, _] | [_] | [] => String::from_utf8_lossy(bytes).into_owned(),
        [0, 0, 0xfe, 0xff, ..] | [0, 0, 0, 0x3c, ..] => utf32(true),
        [0xff, 0xfe, 0, 0, ..] | [0x3c, 0, 0, 0, ..] => utf32(false),
        [0xfe, 0xff, ..] | [0, 0x3c, ..] => utf16(true),
        [0xff, 0xfe, ..] | [0x3c, 0, ..] => utf16(false),
        _ if declares_latin1(bytes) => bytes.iter().map(|&b| char::from(b)).collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    text.strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(text)
}

/// `parse_declaration_encoding` (`pugixml.cpp:2010-2062`) naming ISO-8859-1 or Latin1, any case.
fn declares_latin1(bytes: &[u8]) -> bool {
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    if bytes.len() < 6 || !bytes.starts_with(b"<?xml") || !is_space(bytes[5]) {
        return false;
    }
    let Some(at) = (6..bytes.len().saturating_sub(1))
        .take_while(|&i| bytes[i] != b'?')
        .find(|&i| bytes[i..].starts_with(b"en"))
    else {
        return false;
    };
    let rest = &bytes[at..];
    let Some(rest) = rest.strip_prefix(b"encoding") else {
        return false;
    };
    let rest = rest.trim_ascii_start();
    let Some(rest) = rest.strip_prefix(b"=") else {
        return false;
    };
    let rest = rest.trim_ascii_start();
    let delimiter = if rest.first() == Some(&b'"') {
        b'"'
    } else {
        b'\''
    };
    let Some(rest) = rest.strip_prefix(&[delimiter]) else {
        return false;
    };
    let len = rest
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(b))
        .count();
    if rest.get(len) != Some(&delimiter) {
        return false;
    }
    let name = &rest[..len];
    name.eq_ignore_ascii_case(b"iso-8859-1") || name.eq_ignore_ascii_case(b"latin1")
}

/// `sortInsensitive` (`AutoCompletion.cpp:288-305`) compares `toupper` of signed `char`s, so
/// bytes from 0x80 sort first; `std::sort` on `std::string` compares unsigned bytes. Both run
/// on the word with its `\x1E` suffix. `std::sort` leaves ties in no set order; this keeps them.
fn sort(list: &mut [Completion], ignore_case: bool) {
    if ignore_case {
        let key = |b: u8| b.to_ascii_uppercase() as i8;
        list.sort_by(|a, b| a.bytes().map(key).cmp(b.bytes().map(key)));
    } else {
        list.sort_by(|a, b| a.bytes().cmp(b.bytes()));
    }
}

/// `AutocompleteType` (`AutoCompletion.h:128-131`), picked from the Auto-Completion settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `autocFunc`: every keyword, for Scintilla to select the first match in.
    Api,
    /// `autocFuncBrief`: the keywords that start with the word.
    ApiBrief,
    /// `autocWord`: the document's words.
    Words,
    /// `autocFuncAndWord`: both.
    ApiAndWords,
}

/// The settings `getWordArray` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordSettings {
    /// "Ignore numbers" (`_autocIgnoreNumbers`, on by default).
    pub ignore_numbers: bool,
    /// The document is Normal Text (`L_TEXT`), whose words always match case (`:483-484`).
    pub normal_text: bool,
}

/// `SCI_WORDSTARTPOSITION` with only word characters (`Document::ExtendWordSelect`,
/// `Document.cxx:2115-2142`): where the word before byte `caret` of `text` starts, the start of
/// the range a completion replaces. `caret` itself when no word character is before it.
pub fn word_start(text: &str, caret: usize) -> usize {
    let bytes = text.as_bytes();
    let mut start = caret.min(bytes.len());
    while let Some((c, width)) = charclass::char_before(bytes, start)
        && charclass::class(c) == CharClass::Word
    {
        start -= width;
    }
    start
}

/// A character of the word before the caret, in Scintilla's Unicode classes.
pub fn is_word_char(c: char) -> bool {
    charclass::class(u32::from(c)) == CharClass::Word
}

/// `showAutoComplete(source)` for the caret at byte `caret` of `text`: the list Scintilla
/// shows, empty where Notepad++ shows none. With no `api`, `ignoreCase` is taken as its
/// initial `true`; Notepad++ keeps the previous language's value.
pub fn completions(
    api: Option<&Api>,
    text: &str,
    caret: usize,
    source: Source,
    settings: WordSettings,
) -> Vec<Completion> {
    let bytes = text.as_bytes();
    let caret = caret.min(bytes.len());
    let start = word_start(text, caret);
    if caret == start {
        return Vec::new();
    }
    let len = caret - start;
    if source == Source::Api {
        return match api {
            // `_keyWords` puts a space after every keyword (`AutoCompletion.cpp:1227-1231`).
            Some(api) if len < api.max_len => list_box(&api.sorted, true),
            _ => Vec::new(),
        };
    }
    const BUF_SIZE: usize = 256;
    let mut end = caret;
    while let Some((c, width)) = charclass::char_after(bytes, end)
        && charclass::class(c) == CharClass::Word
    {
        end += width;
    }
    if len >= BUF_SIZE || end - start >= BUF_SIZE {
        return Vec::new();
    }
    let prefix = &bytes[start..caret];
    let ignore_case = api.is_none_or(|api| api.ignore_case);

    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |list: &mut Vec<Completion>, entry: Completion| {
        if seen.insert(entry.clone()) {
            list.push(entry);
        }
    };
    if matches!(source, Source::Words | Source::ApiAndWords)
        && !(settings.ignore_numbers && prefix.iter().all(u8::is_ascii_digit))
    {
        let match_case = !ignore_case || (api.is_none() && settings.normal_text);
        let exclude = &bytes[start..end];
        // A word met again makes the same entry, which `push` drops: skip it before allocating.
        let mut met: HashSet<&[u8]> = HashSet::new();
        let mut pos = 0;
        while let Some(found) = find_word(bytes, prefix, pos, match_case) {
            pos = found.end;
            let w = &bytes[found];
            if w.len() >= BUF_SIZE || w == exclude || !met.insert(w) {
                continue;
            }
            let word = String::from_utf8_lossy(w).into_owned();
            let image = api.and_then(|api| {
                [Image::Keyword, Image::Function]
                    .into_iter()
                    .find(|&image| api.names.contains(&(word.clone(), image)))
            });
            push(&mut list, Completion { word, image });
        }
    }
    if let (Some(api), Source::ApiBrief | Source::ApiAndWords) = (api, source) {
        for keyword in &api.sorted {
            let name = keyword.word.as_bytes();
            let matches = name.len() >= len
                && if ignore_case {
                    name[..len].eq_ignore_ascii_case(prefix)
                } else {
                    &name[..len] == prefix
                };
            if matches {
                push(&mut list, keyword.clone());
            }
        }
    }
    if list.is_empty() {
        return list;
    }
    if matches!(source, Source::Words | Source::ApiAndWords) {
        sort(&mut list, ignore_case);
    }
    // Joined with spaces (`:413-418`).
    list_box(&list, false)
}

/// The items Scintilla's list box makes of the list (`ListBoxX::SetList`,
/// `scintilla/win32/ListBox.cxx:511-535`): it splits at every space, so a keyword with a space
/// in its name becomes several items, and only an item holding a `\x1E` takes the icon after
/// the last one. A trailing space leaves an empty last item.
fn list_box(list: &[Completion], trailing_space: bool) -> Vec<Completion> {
    let mut joined: Vec<u8> = Vec::new();
    for (i, entry) in list.iter().enumerate() {
        if i > 0 {
            joined.push(b' ');
        }
        joined.extend(entry.bytes());
    }
    if trailing_space {
        joined.push(b' ');
    }
    joined
        .split(|&b| b == b' ')
        .map(|item| {
            let (text, image) = match item.iter().rposition(|&b| b == 0x1e) {
                Some(at) => {
                    let image = match &item[at..] {
                        b"\x1e1000" => Some(Image::Function),
                        b"\x1e1001" => Some(Image::Keyword),
                        _ => None,
                    };
                    (&item[..at], image)
                }
                None => (item, None),
            };
            Completion {
                word: String::from_utf8_lossy(text).into_owned(),
                image,
            }
        })
        .collect()
}

/// Scintilla's default word bytes (`CharClassify.cxx:22-34`), which RESearch tests byte by byte.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// The next match at or after `from` of `getWordArray`'s regex
/// `\<prefix[^ \t\n\r.,;:"(){}=<>'+!?\[\]]+` (`AutoCompletion.cpp:477-479`) in Scintilla's
/// RESearch: `\<` needs a word character not preceded by one, the class run is greedy and stays
/// in its line, and without match-case only word characters fold.
/// `prefix` is the non-empty word before the caret; the scan jumps between its first byte's
/// occurrences, as the whole document is searched on every keystroke.
fn find_word(bytes: &[u8], prefix: &[u8], from: usize, match_case: bool) -> Option<Range<usize>> {
    // `[^ \t\n\r.,;:"(){}=<>'+!?\[\]]` as a byte table.
    const STOP: [bool; 256] = {
        let mut table = [false; 256];
        let set = b" \t\n\r.,;:\"(){}=<>'+!?[]";
        let mut i = 0;
        while i < set.len() {
            table[set[i] as usize] = true;
            i += 1;
        }
        table
    };
    let n = prefix.len();
    let &first = prefix.first()?;
    let (lower, upper) = if match_case {
        (first, first)
    } else {
        (first.to_ascii_lowercase(), first.to_ascii_uppercase())
    };
    let last = bytes.len().saturating_sub(n);
    let mut p = from;
    while p < last {
        p += memchr::memchr2(lower, upper, &bytes[p..last])?;
        let bow = (p == 0 || !is_word(bytes[p - 1])) && is_word(bytes[p]);
        let candidate = &bytes[p..p + n];
        let same = if match_case {
            candidate == prefix
        } else {
            candidate.eq_ignore_ascii_case(prefix)
        };
        if bow && same {
            let run = bytes[p + n..]
                .iter()
                .take_while(|&&b| !STOP[usize::from(b)])
                .count();
            if run > 0 {
                return Some(p..p + n + run);
            }
        }
        p += 1;
    }
    None
}

/// A call tip: the function the caret is in, which parameter, which overload. It is also
/// `FunctionCallTip`'s state between updates: the loaded function stays while the name typed
/// starts with it ([`update_call_tip`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallTip {
    /// `_funcName`: the name as typed when the function was loaded, which the tip shows.
    pub name: String,
    /// `_overloads`; empty when the name has no function (`loadFunction` failed).
    pub overloads: Vec<Overload>,
    /// `_currentParam`: separators before the caret.
    pub param: usize,
    /// `_currentOverload`.
    pub overload: usize,
    start_func: u8,
    stop_func: u8,
    param_separator: u8,
}

/// The text Scintilla shows and the range `SCI_CALLTIPSETHLT` highlights, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    pub highlight: Option<Range<usize>>,
}

/// The tip for the caret at byte `caret` of `line` (the line without its line break) once its
/// function is loaded, when there is one to show: `getCursorFunction` twice from nothing loaded,
/// the first loading the function at parameter 0 ([`update_call_tip`]), the second taking the
/// caret's parameter.
pub fn call_tip(api: &Api, line: &str, caret: usize) -> Option<CallTip> {
    let mut loaded = None;
    update_call_tip(api, &mut loaded, line, caret).then_some(())?;
    update_call_tip(api, &mut loaded, line, caret).then_some(())?;
    loaded.filter(|tip| !tip.overloads.is_empty())
}

/// `getCursorFunction` (`FunctionCallTip.cpp:137-303`) over `loaded`, the function loaded by an
/// earlier update of the same language (`None` after `setLanguageXML`, `:76-88`): whether the
/// caret is in a call. Only the text before the caret counts.
///
/// While the name before the caret starts with the loaded name (`strncmp` over the loaded
/// name's length, `:277-285`), the loaded function stays, with its overload, and only the
/// parameter changes. Any other name is loaded (`loadFunction`, `:305-383`) with the first
/// overload and the first parameter, whichever the caret is on: `loadFunction`'s `reset` clears
/// the `_currentParam` just set (`:276-307`, `:453-456`), so the next update moves it; one with
/// no function is loaded with no overloads and is no call, but the next
/// name that starts with it counts as a call with nothing to show (`showCalltip`, `:387-391`).
pub fn update_call_tip(api: &Api, loaded: &mut Option<CallTip>, line: &str, caret: usize) -> bool {
    let Some((name, param)) = cursor_function(api, line, caret) else {
        return false;
    };
    if let Some(tip) = loaded.as_mut() {
        let old = tip.name.as_bytes();
        let same = name.len() >= old.len()
            && if api.ignore_case {
                name[..old.len()].eq_ignore_ascii_case(old)
            } else {
                &name[..old.len()] == old
            };
        if same {
            tip.param = param;
            return true;
        }
    }
    let overloads = load_function(api, name);
    let found = !overloads.is_empty();
    *loaded = Some(CallTip {
        name: String::from_utf8_lossy(name).into_owned(),
        overloads,
        param: 0,
        overload: 0,
        start_func: api.start_func,
        stop_func: api.stop_func,
        param_separator: api.param_separator,
    });
    found
}

/// The tokens and scope stack of `getCursorFunction` (`:137-271`): the function name before the
/// caret and the parameter index.
fn cursor_function<'l>(api: &Api, line: &'l str, caret: usize) -> Option<(&'l [u8], usize)> {
    const MAX_LEN: usize = 256;
    let line = line.as_bytes();
    if caret < 2 || line.len() + 3 >= MAX_LEN || caret > line.len() {
        return None;
    }
    let is_ident =
        |b: u8| b.is_ascii_alphanumeric() || b == b'_' || api.additional_word_chars.contains(&b);

    // Tokens: identifiers and single non-space bytes; string literals are skipped (`:155-191`).
    let mut tokens: Vec<(&[u8], bool)> = Vec::new();
    let mut i = 0;
    while i < caret {
        let ch = line[i];
        if is_ident(ch) {
            let begin = i;
            while i < caret && is_ident(line[i]) {
                i += 1;
            }
            tokens.push((&line[begin..i], true));
            continue;
        }
        match ch {
            b' ' | b'\t' | b'\n' | b'\r' => {}
            b'"' | b'\'' => {
                // `skipStringLiteral` (`FunctionCallTip.h:86-97`).
                i += 1;
                while i < caret && line[i] != ch {
                    if line[i] == b'\\' && i + 1 < caret {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => tokens.push((&line[i..i + 1], false)),
        }
        i += 1;
    }

    // The scope stack (`:193-253`).
    #[derive(Clone, Copy)]
    struct Values {
        last_identifier: Option<usize>,
        last_function_identifier: Option<usize>,
        param: usize,
    }
    let fresh = Values {
        last_identifier: None,
        last_function_identifier: None,
        param: 0,
    };
    let mut stack: Vec<Values> = Vec::new();
    let mut cur = fresh;
    for (i, &(token, is_identifier)) in tokens.iter().enumerate() {
        if is_identifier {
            cur.last_identifier = Some(i);
            continue;
        }
        let ch = token[0];
        if ch == api.start_func {
            stack.push(cur);
            if i > 0 && cur.last_identifier == Some(i - 1) {
                cur.last_function_identifier = cur.last_identifier;
                cur.param = 0;
            } else {
                cur.last_function_identifier = None;
            }
        } else if ch == api.param_separator && cur.last_function_identifier.is_some() {
            cur.param += 1;
        } else if ch == api.stop_func {
            cur = stack.pop().unwrap_or(fresh);
        } else if ch == api.terminal {
            stack.clear();
            cur = fresh;
        }
    }
    while cur.last_function_identifier.is_none() {
        cur = stack.pop()?;
    }
    Some((tokens[cur.last_function_identifier?].0, cur.param))
}

/// `loadFunction` (`:305-383`): the overloads of the first keyword of that name in file order
/// with a `func` attribute; none when that attribute is not `yes`.
fn load_function(api: &Api, name: &[u8]) -> Vec<Overload> {
    let same = |k: &KeyWord| {
        if api.ignore_case {
            k.name.as_bytes().eq_ignore_ascii_case(name)
        } else {
            k.name.as_bytes() == name
        }
    };
    match api
        .keywords
        .iter()
        .filter(|k| same(k))
        .find(|k| k.func != Func::Absent)
    {
        Some(keyword) if keyword.func == Func::Yes => keyword.overloads.clone(),
        _ => Vec::new(),
    }
}

impl CallTip {
    /// `showNextOverload` (`FunctionCallTip.cpp:108-117`).
    pub fn next_overload(&mut self) {
        if !self.overloads.is_empty() {
            self.overload = (self.overload + 1) % self.overloads.len();
        }
    }

    /// `showPrevOverload` (`:119-125`).
    pub fn prev_overload(&mut self) {
        self.overload = self
            .overload
            .checked_sub(1)
            .unwrap_or(self.overloads.len().saturating_sub(1));
    }

    /// `showCalltip` (`:385-451`). When the parameter is past the current overload's, the
    /// first overload with enough parameters becomes current; Notepad++ then shows that
    /// overload's return value and description but still the old overload's parameters,
    /// because it took them by reference before switching (`:394`). `None` with no overloads
    /// (`:387-391`).
    pub fn show(&mut self) -> Option<Shown> {
        let n = self.overloads.len();
        if n == 0 {
            return None;
        }
        let params = &self.overloads[self.overload].params;
        if self.param > params.len()
            && let Some(i) = self
                .overloads
                .iter()
                .position(|o| self.param <= o.params.len())
        {
            self.overload = i;
        }
        let current = &self.overloads[self.overload];

        let mut text: Vec<u8> = Vec::new();
        if n > 1 {
            text.extend_from_slice(format!("\u{1}{} of {}\u{2}", self.overload + 1, n).as_bytes());
        }
        text.extend_from_slice(current.ret_val.as_bytes());
        text.push(b' ');
        text.extend_from_slice(self.name.as_bytes());
        text.push(b' ');
        text.push(self.start_func);
        let mut highlight = None;
        for (i, param) in params.iter().enumerate() {
            if i == self.param && !param.is_empty() {
                highlight = Some(text.len()..text.len() + param.len());
            }
            text.extend_from_slice(param.as_bytes());
            if i + 1 < params.len() {
                text.push(self.param_separator);
                text.push(b' ');
            }
        }
        text.push(self.stop_func);
        if !current.descr.is_empty() {
            text.push(b'\n');
            text.extend_from_slice(current.descr.as_bytes());
        }
        Some(Shown {
            text: String::from_utf8_lossy(&text).into_owned(),
            highlight,
        })
    }
}

#[cfg(test)]
mod tests;
