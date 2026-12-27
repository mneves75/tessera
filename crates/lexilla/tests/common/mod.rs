//! Helpers the incremental and fuzz tests share.

#![allow(dead_code)]

use std::path::Path;

use lexilla::Document;

/// Every lexer Notepad++ selects: the `_lexerID` column of
/// `ScintillaEditView::_langNameInfoArray` (ScintillaEditView.cpp:99-204 at v8.9.9).
pub const NOTEPAD_PLUS_PLUS_LEXERS: &[&str] = &[
    "COBOL",
    "ada",
    "asm",
    "asn1",
    "au3",
    "avs",
    "baan",
    "bash",
    "batch",
    "blitzbasic",
    "caml",
    "cmake",
    "coffeescript",
    "cpp",
    "csound",
    "css",
    "d",
    "diff",
    "erlang",
    "errorlist",
    "escript",
    "escseq",
    "f77",
    "fcST",
    "forth",
    "fortran",
    "freebasic",
    "gdscript",
    "gui4cli",
    "haskell",
    "hollywood",
    "hypertext",
    "ihex",
    "inno",
    "json",
    "kix",
    "latex",
    "lisp",
    "lua",
    "makefile",
    "matlab",
    "mmixal",
    "mssql",
    "nimrod",
    "nncrontab",
    "nsis",
    "null",
    "objc",
    "oscript",
    "pascal",
    "perl",
    "phpscript",
    "powershell",
    "props",
    "ps",
    "purebasic",
    "python",
    "r",
    "raku",
    "rebol",
    "registry",
    "ruby",
    "rust",
    "sas",
    "searchResult",
    "smalltalk",
    "spice",
    "sql",
    "srec",
    "tcl",
    "tehex",
    "tex",
    "toml",
    "txt2tags",
    "user",
    "vb",
    "verilog",
    "vhdl",
    "visualprolog",
    "xml",
    "yaml",
];

/// xorshift64 with a fixed seed: the same inputs on every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value in `0..bound` (`bound > 0`).
    pub fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

/// Tokens that open, close or cross lexer states in C, Python, HTML/PHP/JS and the UDL below:
/// quotes, comment and string delimiters, preprocessor lines, script and server blocks, line
/// ends of both kinds, a multi-byte character, folders and keywords.
pub const TOKENS: &[&str] = &[
    "\n",
    "\r\n",
    " ",
    "\t",
    "\"",
    "'",
    "\\",
    "/*",
    "*/",
    "//",
    "#",
    "#if 0\n",
    "#endif\n",
    "#define X ",
    "{",
    "}",
    "(",
    ")",
    ";",
    "if ",
    "else ",
    "return ",
    "int ",
    "class ",
    "def ",
    "'''",
    "\"\"\"",
    "<",
    ">",
    "</",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<?php ",
    "?>",
    "<%",
    "%>",
    "<!--",
    "-->",
    "<![CDATA[",
    "]]>",
    "&amp;",
    "=",
    "x",
    "abc",
    "1",
    "0x1F",
    "3.14",
    "é",
    "сыр",
    "`",
    "$",
    "@",
    "R\"(",
    ")\"",
];

/// A string of `count` tokens.
pub fn token_soup(rng: &mut Rng, count: usize) -> String {
    (0..count)
        .map(|_| TOKENS[rng.below(TOKENS.len())])
        .collect()
}

/// An example from Lexilla's corpus.
pub fn example(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("upstream/lexilla/test/examples")
        .join(relative);
    String::from_utf8(std::fs::read(&path).expect("example")).expect("example is UTF-8")
}

/// A small user-defined language, set up the way Notepad++'s `setUserLexer` sets one
/// (ScintillaEditView.cpp:1096-1208): the lists `setLexerMapper` names go in as properties
/// (UserDefineDialog.h:227-239), the rest as word lists in order, so KEYWORDS1 is list 7.
pub fn set_up_udl(doc: &mut Document) {
    let properties = [
        ("fold", "1"),
        ("userDefine.isCaseIgnored", "0"),
        ("userDefine.allowFoldOfComments", "1"),
        ("userDefine.foldCompact", "0"),
        ("userDefine.comments", "00// 01 02 03/* 04*/"),
        ("userDefine.delimiters", "00\" 01\\ 02\" 03' 04\\ 05'"),
        ("userDefine.operators1", "+ - = ( ) ; < >"),
        ("userDefine.foldersInCode1Open", "{"),
        ("userDefine.foldersInCode1Close", "}"),
        ("userDefine.forcePureLC", "0"),
        ("userDefine.decimalSeparator", "0"),
        ("userDefine.nesting.02", "0"),
    ];
    for (key, value) in properties {
        doc.set_property(key, value).expect("UDL property");
    }
    // KEYWORDS1 (SCE_USER_KWLIST_KEYWORDS1, the eighth SCI_SETKEYWORDS call).
    doc.set_keywords(7, "if else while return def class")
        .expect("UDL keywords");
}

/// Line starts computed from the text alone: after every LF, and after every CR not followed by
/// an LF (CellBuffer's line ends, CellBuffer.cxx:906-927).
pub fn scanned_line_starts(text: &[u8]) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, &byte) in text.iter().enumerate() {
        if byte == b'\n' || (byte == b'\r' && text.get(i + 1) != Some(&b'\n')) {
            starts.push(i + 1);
        }
    }
    starts
}

/// The document's line starts, which its edits maintain, against a scan of its text.
pub fn assert_lines_match_text(doc: &Document) {
    let kept: Vec<usize> = (0..doc.line_count())
        .map(|line| doc.line_start(line).expect("line start"))
        .collect();
    assert_eq!(
        kept,
        scanned_line_starts(doc.text()),
        "line starts after edits"
    );
}
