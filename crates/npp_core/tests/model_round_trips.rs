//! MODEL-RT-1: each model file Notepad++ v8.9.9 ships, read by Tessera's reader and written back
//! by its writer. Byte identity holds for none of them, because Notepad++'s own save reformats
//! each one (pugixml's layout, `writeStyle2Element`, `writeShortcuts`), so the check is semantic
//! identity: the written XML has the same elements, attributes, text and comments as the input,
//! layout aside, except for the rewrites Notepad++'s writer itself makes, each listed with its
//! source in [`notepad_plus_plus_rewrite`]; and the written file is a fixed point of the writer.
//!
//! Shipped files: `src/stylers.model.xml`, `src/langs.model.xml`, `installer/themes/*.xml`, and
//! `SHORTCUT_XML_CONTENT` (`src/MISC/Common/NppConstants.h:408`, the shortcuts.xml Notepad++
//! generates). Not covered, with the reason: no `config.model.xml` ships (Notepad++ writes
//! config.xml from its defaults; `tests/config.rs` covers that writer); Tessera neither reads nor
//! writes contextMenu.xml (`CONTEXTMENU_XML_CONTENT`); `functionList/`, `nativeLang/` and `APIs/`
//! are read only.
//!
//! The files are read from the clone that `TESSERA_NPP_ORACLE` names; without it the test is
//! skipped.

use std::fs;
use std::path::{Path, PathBuf};

use npp_core::formats::langs::LangsFile;
use npp_core::formats::shortcuts::ShortcutsFile;
use npp_core::formats::stylers::StylersFile;
use roxmltree::{Document, Node, NodeType};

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

/// pugixml's `as_int` (`pugixml.cpp`, `string_to_integer`): optional spaces and sign, then decimal
/// or `0x` hex digits up to the first other character; no digits read as 0, `""` included.
fn as_int(text: &str) -> i64 {
    let text = text.trim_start();
    let (negative, rest) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let (radix, digits) = match rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        Some(hex) => (16, hex),
        None => (10, rest),
    };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let value = i64::from_str_radix(&digits[..end], radix).unwrap_or(0);
    if negative { -value } else { value }
}

/// The rewrites Notepad++'s own writer makes to an attribute of a style it loaded and saves
/// unchanged: `feedStyleArray` reads with `intAttribute` (`Parameters.cpp:5504-5514`, pugixml's
/// `as_int`) and `writeStyle2Element` (`:8983-9044`) writes back. `Some` is the value written,
/// `None` drops the attribute.
fn notepad_plus_plus_rewrite(element: &str, name: &str, value: &str) -> Option<String> {
    if !matches!(element, "WordsStyle" | "WidgetStyle") {
        return Some(value.to_owned());
    }
    match name {
        // Six upper-case digits (`:8986-9000`).
        "fgColor" | "bgColor" => Some(value.to_ascii_uppercase()),
        // Removed when `COLORSTYLE_ALL` (3), else the number (`:9002-9009`).
        "colorStyle" => Some(as_int(value))
            .filter(|n| *n != 3)
            .map(|n| n.to_string()),
        // 0 is written empty (`:9021-9027`).
        "fontSize" => Some(match as_int(value) {
            0 => String::new(),
            n => n.to_string(),
        }),
        // The number (`:9029-9032`): an empty value reads as 0 and is written `0`.
        "fontStyle" => Some(as_int(value).to_string()),
        _ => Some(value.to_owned()),
    }
}

/// Which writer's rewrites the expected tree takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rewrite {
    /// The written file, as it is.
    None,
    /// `writeStyle2Element` on each style ([`notepad_plus_plus_rewrite`]).
    Styles,
    /// `writeShortcuts` (`Parameters.cpp:5025-5090`): the first of each of the five sections is
    /// removed from `<NotepadPlus>` and a section rebuilt from the model is appended, in this
    /// order, so what else the root holds comes first and comments inside a section are gone.
    Shortcuts,
}

const SHORTCUT_SECTIONS: [&str; 5] = [
    "InternalCommands",
    "Macros",
    "UserDefinedCommands",
    "PluginCommands",
    "ScintillaKeys",
];

/// One node and its subtree, layout aside: elements with their attributes in order, non-blank
/// text trimmed, comments trimmed, one line per node.
fn walk(node: Node<'_, '_>, depth: usize, rewrite: Rewrite, comments: bool, out: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    match node.node_type() {
        NodeType::Element => {
            let name = node.tag_name().name();
            let attrs: Vec<String> = node
                .attributes()
                .filter_map(|a| {
                    let value = if rewrite == Rewrite::Styles {
                        notepad_plus_plus_rewrite(name, a.name(), a.value())?
                    } else {
                        a.value().to_owned()
                    };
                    Some(format!("{}={value:?}", a.name()))
                })
                .collect();
            out.push(format!("{indent}<{name} {}>", attrs.join(" ")));
            if rewrite == Rewrite::Shortcuts && depth == 0 {
                let first = |section: &str| {
                    node.children()
                        .find(|c| c.is_element() && c.tag_name().name() == section)
                };
                for child in node.children() {
                    let moved = SHORTCUT_SECTIONS
                        .iter()
                        .any(|section| first(section) == Some(child));
                    if !moved {
                        walk(child, 1, rewrite, comments, out);
                    }
                }
                for section in SHORTCUT_SECTIONS {
                    match first(section) {
                        Some(child) => walk(child, 1, rewrite, false, out),
                        None => out.push(format!("  <{section} >")),
                    }
                }
            } else {
                for child in node.children() {
                    walk(child, depth + 1, rewrite, comments, out);
                }
            }
        }
        NodeType::Text => {
            let text = node.text().unwrap_or("").trim();
            if !text.is_empty() {
                out.push(format!("{indent}text {text:?}"));
            }
        }
        NodeType::Comment if comments => {
            // XML 1.0 §2.11: CR LF is LF everywhere, comments included; roxmltree leaves
            // comments as written, and Notepad++ saves with CR LF (`format_save_file_text`).
            let text = node.text().unwrap_or("").trim().replace("\r\n", "\n");
            out.push(format!("{indent}comment {text:?}"));
        }
        NodeType::Comment => {}
        NodeType::Root | NodeType::PI => {
            for child in node.children() {
                walk(child, depth, rewrite, comments, out);
            }
        }
    }
}

fn outline(xml: &str, rewrite: Rewrite) -> Vec<String> {
    let doc = Document::parse(xml).expect("well-formed");
    let mut out = Vec::new();
    walk(doc.root(), 0, rewrite, true, &mut out);
    out
}

/// Semantic identity: the input with Notepad++'s rewrites applied reads as the written file.
fn assert_same_tree(name: &str, input: &str, written: &str, rewrite: Rewrite) {
    let expected = outline(input, rewrite);
    let got = outline(written, Rewrite::None);
    if expected != got {
        let first = expected
            .iter()
            .zip(&got)
            .position(|(a, b)| a != b)
            .unwrap_or(expected.len().min(got.len()));
        panic!(
            "{name}: written tree differs at node {first} ({} vs {} nodes)\n  expected {:?}\n  got      {:?}",
            expected.len(),
            got.len(),
            expected.get(first),
            got.get(first)
        );
    }
}

/// `SHORTCUT_XML_CONTENT`'s bytes: the C string literal, one source line per `\`-continued line.
fn shortcut_xml_content(power_editor: &Path) -> String {
    let header = utf8(&read(&power_editor.join("src/MISC/Common/NppConstants.h")));
    let start = header
        .find("SHORTCUT_XML_CONTENT[] = \"\\\n")
        .expect("SHORTCUT_XML_CONTENT");
    let body = &header[start..];
    let body = &body[body.find('\n').expect("a body") + 1..];
    let end = body.find("\n\";").expect("the literal's end");
    let mut out = String::new();
    for line in body[..end].lines() {
        let line = line.strip_suffix('\\').expect("a continued line");
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('r') => out.push('\r'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c @ ('"' | '\\' | '\'')) => out.push(c),
                other => panic!("escape \\{other:?} in SHORTCUT_XML_CONTENT"),
            }
        }
    }
    out
}

fn stylers_round_trip(name: &str, input: &[u8]) {
    let file = StylersFile::parse(input).unwrap_or_else(|e| panic!("{name}: {e}"));
    let written = file.to_bytes();
    let again = StylersFile::parse(&written).unwrap_or_else(|e| panic!("{name} written: {e}"));
    assert_eq!(again.stylers, file.stylers, "{name}: model");
    assert_eq!(again.to_bytes(), written, "{name}: fixed point");
    assert_same_tree(name, &utf8(input), &utf8(&written), Rewrite::Styles);
}

#[test]
fn shipped_model_files_round_trip() {
    let Some(pe) = oracle() else {
        eprintln!(
            "skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone to run the oracle"
        );
        return;
    };

    stylers_round_trip(
        "stylers.model.xml",
        &read(&pe.join("src/stylers.model.xml")),
    );
    let mut themes: Vec<PathBuf> = fs::read_dir(pe.join("installer/themes"))
        .expect("installer/themes")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "xml"))
        .collect();
    themes.sort();
    assert_eq!(themes.len(), 22, "the themes v8.9.9 ships");
    for theme in &themes {
        stylers_round_trip(&theme.display().to_string(), &read(theme));
    }

    let input = read(&pe.join("src/langs.model.xml"));
    let file = LangsFile::parse(&input).expect("langs.model.xml");
    let written = file.to_bytes();
    let again = LangsFile::parse(&written).expect("written langs");
    assert_eq!(again.langs, file.langs, "langs.model.xml: model");
    assert_eq!(again.to_bytes(), written, "langs.model.xml: fixed point");
    assert_same_tree(
        "langs.model.xml",
        &utf8(&input),
        &utf8(&written),
        Rewrite::None,
    );

    // Notepad++ never rewrites an unchanged shortcuts.xml (`_isAnyShortcutModified`,
    // `Parameters.cpp:5018`); its writer, forced, is checked like the others.
    let content = shortcut_xml_content(&pe);
    let file = ShortcutsFile::parse(content.as_bytes()).expect("SHORTCUT_XML_CONTENT");
    assert_eq!(
        file.bytes(),
        ShortcutsFile::shipped().bytes(),
        "Tessera's copy is the shipped one"
    );
    assert_eq!(
        file.changed_bytes(),
        Ok(None),
        "an unchanged file is not rewritten"
    );
    let written = file.written().expect("writes");
    let again = ShortcutsFile::parse(&written).expect("written shortcuts");
    assert_eq!(again.shortcuts, file.shortcuts, "shortcuts.xml: model");
    assert_eq!(
        again.written().expect("writes"),
        written,
        "shortcuts.xml: fixed point"
    );
    assert_same_tree(
        "shortcuts.xml",
        &content,
        &utf8(&written),
        Rewrite::Shortcuts,
    );
}
