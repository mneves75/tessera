//! `langs.xml` (chapter `docs/spec/02-formats/langs.md`) and the choice of a file's language.

use super::xml::Tree;
use super::{FormatError, equal_ignoring_ascii_case, is_in_list};
use crate::formats::stylers::Stylers;

macro_rules! lang_types {
    ($($variant:ident = $name:literal, $short:literal, $long:literal, $lexer:literal;)*) => {
        /// Notepad++'s `LangType` from `L_TEXT` to `L_STTXT`, in its order
        /// (`ScintillaComponent/ScintillaEditView.cpp:99-204`, `_langNameInfoArray`). External
        /// lexers (`L_EXTERNAL` and after) are not supported.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum LangType {
            $($variant,)*
        }

        impl LangType {
            /// Every language type, in `LangType` order.
            pub const ALL: &[LangType] = &[$(LangType::$variant,)*];

            /// `_langName`: the key of a `<Language>` and of a `<LexerType>`.
            pub fn lang_name(self) -> &'static str {
                match self { $(LangType::$variant => $name,)* }
            }

            /// `_shortName`: the status bar's text.
            pub fn short_name(self) -> &'static str {
                match self { $(LangType::$variant => $short,)* }
            }

            /// `_longName`: the file-type description.
            pub fn long_name(self) -> &'static str {
                match self { $(LangType::$variant => $long,)* }
            }

            /// `_lexerID`: the Lexilla lexer name, `"null"` for none.
            pub fn lexer_id(self) -> &'static str {
                match self { $(LangType::$variant => $lexer,)* }
            }
        }
    };
}

lang_types! {
    Text = "normal", "Normal text", "Normal text file", "null";
    Php = "php", "PHP", "PHP Hypertext Preprocessor file", "phpscript";
    C = "c", "C", "C source file", "cpp";
    Cpp = "cpp", "C++", "C++ source file", "cpp";
    Cs = "cs", "C#", "C# source file", "cpp";
    Objc = "objc", "Objective-C", "Objective-C source file", "objc";
    Java = "java", "Java", "Java source file", "cpp";
    Rc = "rc", "RC", "Windows Resource file", "cpp";
    Html = "html", "HTML", "Hyper Text Markup Language file", "hypertext";
    Xml = "xml", "XML", "eXtensible Markup Language file", "xml";
    Makefile = "makefile", "Makefile", "Makefile", "makefile";
    Pascal = "pascal", "Pascal", "Pascal source file", "pascal";
    Batch = "batch", "Batch", "Batch file", "batch";
    Ini = "ini", "ini", "MS ini file", "props";
    Ascii = "nfo", "NFO", "MSDOS Style/ASCII Art", "null";
    User = "udf", "udf", "User Defined language file", "user";
    Asp = "asp", "ASP", "Active Server Pages script file", "hypertext";
    Sql = "sql", "SQL", "Structured Query Language file", "sql";
    Vb = "vb", "Visual Basic", "Visual Basic file", "vb";
    JsEmbedded = "javascript", "Embedded JS", "Embedded JavaScript", "cpp";
    Css = "css", "CSS", "Cascade Style Sheets File", "css";
    Perl = "perl", "Perl", "Perl source file", "perl";
    Python = "python", "Python", "Python file", "python";
    Lua = "lua", "Lua", "Lua source File", "lua";
    Tex = "tex", "TeX", "TeX file", "tex";
    Fortran = "fortran", "Fortran free form", "Fortran free form source file", "fortran";
    Bash = "bash", "Shell", "Unix script file", "bash";
    Flash = "actionscript", "ActionScript", "Flash ActionScript file", "cpp";
    Nsis = "nsis", "NSIS", "Nullsoft Scriptable Install System script file", "nsis";
    Tcl = "tcl", "TCL", "Tool Command Language file", "tcl";
    Lisp = "lisp", "Lisp", "List Processing language file", "lisp";
    Scheme = "scheme", "Scheme", "Scheme file", "lisp";
    Asm = "asm", "Assembly", "Assembly language source file", "asm";
    Diff = "diff", "Diff", "Diff file", "diff";
    Props = "props", "Properties file", "Properties file", "props";
    Ps = "postscript", "PostScript", "PostScript file", "ps";
    Ruby = "ruby", "Ruby", "Ruby file", "ruby";
    Smalltalk = "smalltalk", "Smalltalk", "Smalltalk file", "smalltalk";
    Vhdl = "vhdl", "VHDL", "VHSIC Hardware Description Language file", "vhdl";
    Kix = "kix", "KiXtart", "KiXtart file", "kix";
    Au3 = "autoit", "AutoIt", "AutoIt", "au3";
    Caml = "caml", "CAML", "Categorical Abstract Machine Language", "caml";
    Ada = "ada", "Ada", "Ada file", "ada";
    Verilog = "verilog", "Verilog", "Verilog file", "verilog";
    Matlab = "matlab", "MATLAB", "MATrix LABoratory", "matlab";
    Haskell = "haskell", "Haskell", "Haskell", "haskell";
    Inno = "inno", "Inno Setup", "Inno Setup script", "inno";
    SearchResult = "searchResult", "Internal Search", "Internal Search", "searchResult";
    Cmake = "cmake", "CMake", "CMake file", "cmake";
    Yaml = "yaml", "YAML", "YAML Ain't Markup Language", "yaml";
    Cobol = "cobol", "COBOL", "COmmon Business Oriented Language", "COBOL";
    Gui4cli = "gui4cli", "Gui4Cli", "Gui4Cli file", "gui4cli";
    D = "d", "D", "D programming language", "d";
    Powershell = "powershell", "PowerShell", "Windows PowerShell", "powershell";
    R = "r", "R", "R programming language", "r";
    Jsp = "jsp", "JSP", "JavaServer Pages script file", "hypertext";
    Coffeescript = "coffeescript", "CoffeeScript", "CoffeeScript file", "coffeescript";
    Json = "json", "json", "JSON file", "json";
    Javascript = "javascript.js", "JavaScript", "JavaScript file", "cpp";
    Fortran77 = "fortran77", "Fortran fixed form", "Fortran fixed form source file", "f77";
    Baanc = "baanc", "BaanC", "BaanC File", "baan";
    Srec = "srec", "S-Record", "Motorola S-Record binary data", "srec";
    Ihex = "ihex", "Intel HEX", "Intel HEX binary data", "ihex";
    Tehex = "tehex", "Tektronix extended HEX", "Tektronix extended HEX binary data", "tehex";
    Swift = "swift", "Swift", "Swift file", "cpp";
    Asn1 = "asn1", "ASN.1", "Abstract Syntax Notation One file", "asn1";
    Avs = "avs", "AviSynth", "AviSynth scripts files", "avs";
    Blitzbasic = "blitzbasic", "BlitzBasic", "BlitzBasic file", "blitzbasic";
    Purebasic = "purebasic", "PureBasic", "PureBasic file", "purebasic";
    Freebasic = "freebasic", "FreeBasic", "FreeBasic file", "freebasic";
    Csound = "csound", "Csound", "Csound file", "csound";
    Erlang = "erlang", "Erlang", "Erlang file", "erlang";
    Escript = "escript", "ESCRIPT", "ESCRIPT file", "escript";
    Forth = "forth", "Forth", "Forth file", "forth";
    Latex = "latex", "LaTeX", "LaTeX file", "latex";
    Mmixal = "mmixal", "MMIXAL", "MMIXAL file", "mmixal";
    Nim = "nim", "Nim", "Nim file", "nimrod";
    Nncrontab = "nncrontab", "Nncrontab", "extended crontab file", "nncrontab";
    Oscript = "oscript", "OScript", "OScript source file", "oscript";
    Rebol = "rebol", "REBOL", "REBOL file", "rebol";
    Registry = "registry", "registry", "registry file", "registry";
    Rust = "rust", "Rust", "Rust file", "rust";
    Spice = "spice", "Spice", "spice file", "spice";
    Txt2tags = "txt2tags", "txt2tags", "txt2tags file", "txt2tags";
    Visualprolog = "visualprolog", "Visual Prolog", "Visual Prolog file", "visualprolog";
    Typescript = "typescript", "TypeScript", "TypeScript file", "cpp";
    Json5 = "json5", "json5", "JSON5 file", "json";
    Mssql = "mssql", "mssql", "Microsoft Transact-SQL (SQL Server) file", "mssql";
    Gdscript = "gdscript", "GDScript", "GDScript file", "gdscript";
    Hollywood = "hollywood", "Hollywood", "Hollywood script", "hollywood";
    Golang = "go", "Go", "Go source file", "cpp";
    Raku = "raku", "Raku", "Raku source file", "raku";
    Toml = "toml", "TOML", "Tom's Obvious Minimal Language file", "toml";
    Sas = "sas", "SAS", "SAS file", "sas";
    Errorlist = "errorlist", "ErrorList", "ErrorList file", "errorlist";
    Escseq = "escseq", "EscapeSequence (ANSI)", "Escape Sequence (ANSI) file", "escseq";
    Sttxt = "fcST", "Structured Text", "IEC 61131-3 Structured Text file", "fcST";
}

impl LangType {
    /// `NppParameters::getLangIDFromStr` (`Parameters.cpp:5765-5785`): the type whose
    /// `_langName` equals `name` exactly, plain text otherwise.
    pub fn from_lang_name(name: &str) -> LangType {
        Self::ALL
            .iter()
            .copied()
            .find(|lang| lang.lang_name() == name)
            .unwrap_or(LangType::Text)
    }
}

/// `NB_LANG` (`Parameters.h:1363`): languages after the 100th are not read (LANG-KW-3).
pub const NB_LANG: usize = 100;

/// `NB_LIST` (`MISC/Common/NppConstants.h:336`): the slots of a language's word table.
pub const NB_LIST: usize = 20;

/// `getKwClassFromName` (`Parameters.cpp:675-697`, LANG-KW-1): `instre1` 0, `instre2` 1,
/// `type1`…`type7` 2…8, `substyle1`…`substyle8` 9…16, a single digit `0`…`8` itself; `None`
/// where upstream answers −1.
pub fn keyword_class(name: &str) -> Option<usize> {
    const NAMES: [&str; 17] = [
        "instre1",
        "instre2",
        "type1",
        "type2",
        "type3",
        "type4",
        "type5",
        "type6",
        "type7",
        "substyle1",
        "substyle2",
        "substyle3",
        "substyle4",
        "substyle5",
        "substyle6",
        "substyle7",
        "substyle8",
    ];
    if let Some(index) = NAMES.iter().position(|n| *n == name) {
        return Some(index);
    }
    match name.as_bytes() {
        [digit @ b'0'..=b'8'] => Some(usize::from(digit - b'0')),
        _ => None,
    }
}

/// A language's tab override (`Lang::setTabInfo`, `Parameters.h:997-1005`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabSettings {
    /// 1…127.
    pub size: u8,
    pub replace_by_spaces: bool,
}

impl TabSettings {
    /// `setTabInfo`: −1 or a value whose low 7 bits are 0 sets nothing.
    pub fn from_info(info: i32) -> Option<Self> {
        let size = (info & 0x7F) as u8;
        (info != -1 && size != 0).then_some(TabSettings {
            size,
            replace_by_spaces: info & 0x80 != 0,
        })
    }

    /// `Lang::getTabInfo` (`Parameters.h:1023-1027`): −1 when not set.
    pub fn info(tab: Option<Self>) -> i32 {
        tab.map_or(-1, |t| {
            (if t.replace_by_spaces { 0x80 } else { 0 }) | i32::from(t.size)
        })
    }
}

/// One `<Language>`, as `feedKeyWordsParameters` reads it into a `Lang`
/// (`Parameters.cpp:5982-6034`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    /// The `name` attribute.
    pub name: String,
    /// `getLangIDFromStr(name)`.
    pub lang: LangType,
    /// `ext`: extensions without the dot, separated by spaces.
    pub ext: String,
    pub comment_line: String,
    pub comment_start: String,
    pub comment_end: String,
    pub tab: Option<TabSettings>,
    pub backspace_unindent: bool,
    /// The word table; an empty slot has no list (LANG-KW-2).
    pub keywords: [String; NB_LIST],
}

/// What Notepad++ holds of a `langs.xml`: its languages in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Langs {
    pub languages: Vec<Language>,
}

impl Langs {
    /// The first language called `name`.
    pub fn language(&self, name: &str) -> Option<&Language> {
        self.languages.iter().find(|l| l.name == name)
    }
}

/// A `langs.xml` file: the model and the document it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LangsFile {
    pub langs: Langs,
    tree: Tree,
}

impl LangsFile {
    /// `NppParameters::feedKeyWordsParameters` (`Parameters.cpp:5982-6034`) over the file.
    /// No `<Languages>` gives no languages.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let tree = Tree::parse(bytes)?;
        let root = tree
            .root_element("NotepadPlus")
            .ok_or(FormatError::WrongRoot)?;
        let mut languages = Vec::new();
        if let Some(list) = tree.first_child_named(root, "Languages") {
            for node in tree.children_named(list, "Language") {
                // The counter only advances for a named language (`:5992-6031`).
                if languages.len() == NB_LANG {
                    break;
                }
                let Some(name) = tree.attribute(node, "name") else {
                    continue;
                };
                let text = |attribute| tree.attribute(node, attribute).unwrap_or("").to_owned();
                let mut keywords: [String; NB_LIST] = Default::default();
                for list in tree.children_named(node, "Keywords") {
                    let class = tree.attribute(list, "name").and_then(keyword_class);
                    let words = tree.first_child_value(list).unwrap_or("");
                    // `KEYWORDSET_MAX` is 30 (`scintilla/include/Scintilla.h:1215`), above every
                    // class `getKwClassFromName` answers.
                    if let Some(class) = class
                        && !words.is_empty()
                    {
                        words.clone_into(&mut keywords[class]);
                    }
                }
                languages.push(Language {
                    name: name.to_owned(),
                    lang: LangType::from_lang_name(name),
                    ext: text("ext"),
                    comment_line: text("commentLine"),
                    comment_start: text("commentStart"),
                    comment_end: text("commentEnd"),
                    tab: TabSettings::from_info(tree.int_attribute(node, "tabSettings", -1)),
                    backspace_unindent: yes_no(&tree, node, "backspaceUnindent"),
                    keywords,
                });
            }
        }
        Ok(LangsFile {
            langs: Langs { languages },
            tree,
        })
    }

    /// The file Notepad++ saves. Its only `langs.xml` write is `insertTabInfo`
    /// (`Parameters.cpp:8943-8981`), which sets `tabSettings` and `backspaceUnindent` on a
    /// language and saves the whole document; it runs here for each language whose tab settings
    /// differ from the file's, so an unchanged model changes no attribute. The n-th language of a
    /// name is matched with the n-th `<Language>` of that name.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut tree = self.tree.clone();
        if let Some(root) = tree.root_element("NotepadPlus")
            && let Some(list) = tree.first_child_named(root, "Languages")
        {
            let nodes: Vec<usize> = tree.children_named(list, "Language").collect();
            let mut used = vec![false; nodes.len()];
            for language in &self.langs.languages {
                let Some(slot) = (0..nodes.len()).find(|&i| {
                    !used[i] && tree.attribute(nodes[i], "name") == Some(language.name.as_str())
                }) else {
                    continue;
                };
                used[slot] = true;
                let node = nodes[slot];
                let tab = TabSettings::from_info(tree.int_attribute(node, "tabSettings", -1));
                if tab != language.tab
                    || yes_no(&tree, node, "backspaceUnindent") != language.backspace_unindent
                {
                    let info = TabSettings::info(language.tab).to_string();
                    tree.set_attribute(node, "tabSettings", &info);
                    let flag = if language.backspace_unindent {
                        "yes"
                    } else {
                        "no"
                    };
                    tree.set_attribute(node, "backspaceUnindent", flag);
                }
            }
        }
        tree.to_bytes()
    }
}

/// `getBoolAttribute(elem, name)` (`Parameters.cpp:719-730`): `"yes"` is true, anything else is
/// the default, false.
fn yes_no(tree: &Tree, node: usize, name: &str) -> bool {
    tree.attribute(node, name) == Some("yes")
}

/// `blockSize` (`ScintillaComponent/Buffer.cpp:56`): the first read of a file on load is the
/// content language detection sees (LANG-HEAD-1).
pub const DETECT_BLOCK_BYTES: usize = 128 * 1024 + 4;

/// `PathFindFileName`: the text after the last `/` or `\` (Wine semantics, both separators, as
/// the archived extract `tools/gen_lexer_goldens/oracle/editview/BufferLanguage.cpp:18-32`).
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// `PathFindExtension` (Wine 10.0 `PathFindExtensionW`): the text after the last `.`, when no
/// space or separator follows that dot anywhere; `None` when there is no such dot.
pub(crate) fn extension(path: &str) -> Option<&str> {
    let mut last_dot = None;
    for (at, c) in path.char_indices() {
        match c {
            '\\' | '/' | ' ' => last_dot = None,
            '.' => last_dot = Some(at),
            _ => {}
        }
    }
    last_dot.map(|at| &path[at + 1..])
}

/// `NppParameters::getLangFromExt` (`Parameters.cpp:4457-4480`, LANG-EXT-2): a lexer's user
/// extensions first, in the styles' sorted order, then the languages' `ext` lists from the last
/// language to the first.
pub fn lang_from_ext(ext: &str, langs: &Langs, stylers: Option<&Stylers>) -> LangType {
    if let Some(stylers) = stylers {
        for lexer in stylers.sorted_lexers() {
            if is_in_list(ext, &lexer.user_ext) {
                return LangType::from_lang_name(&lexer.name);
            }
        }
    }
    langs
        .languages
        .iter()
        .rev()
        .find(|l| !l.ext.is_empty() && is_in_list(ext, &l.ext))
        .map_or(LangType::Text, |l| l.lang)
}

/// The language half of `Buffer::setFileName` (`ScintillaComponent/Buffer.cpp:311-344`):
/// LANG-EXT-1, LANG-EXT-2, then the exact file names of LANG-NAME-1, ignoring case.
///
/// A user-defined language claiming the extension wins first upstream (`:318-324`); user-defined
/// languages are ticket 8 of M4, so that step is the caller's.
pub fn lang_from_path(path: &str, langs: &Langs, stylers: Option<&Stylers>) -> LangType {
    let found = extension(path).map_or(LangType::Text, |ext| lang_from_ext(ext, langs, stylers));
    if found != LangType::Text {
        return found;
    }
    const NAMES: [(&str, LangType); 11] = [
        ("makefile", LangType::Makefile),
        ("GNUmakefile", LangType::Makefile),
        ("CmakeLists.txt", LangType::Cmake),
        ("SConstruct", LangType::Python),
        ("SConscript", LangType::Python),
        ("wscript", LangType::Python),
        ("Rakefile", LangType::Ruby),
        ("Vagrantfile", LangType::Ruby),
        ("crontab", LangType::Bash),
        ("PKGBUILD", LangType::Bash),
        ("APKBUILD", LangType::Bash),
    ];
    let name: Vec<u16> = file_name(path).encode_utf16().collect();
    NAMES
        .iter()
        .find(|(known, _)| {
            equal_ignoring_ascii_case(&name, &known.encode_utf16().collect::<Vec<_>>())
        })
        .map_or(LangType::Text, |(_, lang)| *lang)
}

/// `FileManager::detectLanguageFromTextBeginning` (`ScintillaComponent/Buffer.cpp:1947-2039`,
/// LANG-HEAD-1): past a byte order mark and leading spaces, tabs, CR and LF, the first line of
/// at most 40 bytes is tested for a shebang (an interpreter name anywhere in it, in table order)
/// or one of five prefixes.
pub fn lang_from_text_beginning(data: &[u8]) -> LangType {
    detect_language(data.iter().copied())
}

fn detect_language(mut bytes: impl Iterator<Item = u8>) -> LangType {
    // Notepad++ ignores documents of three bytes or fewer, including a lone BOM.
    let mut head = [0; 4];
    for slot in &mut head {
        let Some(byte) = bytes.next() else {
            return LangType::Text;
        };
        *slot = byte;
    }
    let skip = match &head[..3] {
        b"\xEF\xBB\xBF" | b"\xFE\xFF\x00" | b"\xFF\xFE\x00" => 3,
        _ => 0,
    };
    let content = head
        .into_iter()
        .skip(skip)
        .chain(bytes)
        .skip_while(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'));
    let mut line = [0; 40];
    let mut len = 0;
    for byte in content
        .take(line.len())
        .take_while(|b| !matches!(b, b'\r' | b'\n'))
    {
        line[len] = byte;
        len += 1;
    }
    let line = &line[..len];

    if line.starts_with(b"#!") {
        const SHEBANG: [(&[u8], LangType); 6] = [
            (b"sh", LangType::Bash),
            (b"python", LangType::Python),
            (b"perl", LangType::Perl),
            (b"php", LangType::Php),
            (b"ruby", LangType::Ruby),
            (b"node", LangType::Javascript),
        ];
        return SHEBANG
            .iter()
            .find(|(name, _)| line.windows(name.len()).any(|w| w == *name))
            .map_or(LangType::Text, |(_, lang)| *lang);
    }
    const FIRST_LINE: [(&[u8], LangType); 5] = [
        (b"<?xml", LangType::Xml),
        (b"<?php", LangType::Php),
        (b"<html", LangType::Html),
        (b"<!DOCTYPE html", LangType::Html),
        (b"<?", LangType::Php),
    ];
    FIRST_LINE
        .iter()
        .find(|(prefix, _)| line.starts_with(prefix))
        .map_or(LangType::Text, |(_, lang)| *lang)
}

/// The language a file opens with: from its path, and when that is plain text from the first
/// [`DETECT_BLOCK_BYTES`] of its content as read from disk (`Buffer.cpp:1033`, `:1067-1068`,
/// `:2275-2278`).
pub fn lang_on_load(
    path: &str,
    content: &[u8],
    langs: &Langs,
    stylers: Option<&Stylers>,
) -> LangType {
    match lang_from_path(path, langs, stylers) {
        LangType::Text => {
            lang_from_text_beginning(&content[..content.len().min(DETECT_BLOCK_BYTES)])
        }
        lang => lang,
    }
}

/// The language after a rename (`Buffer::setFileName`, `Buffer.cpp:347-357`): a language picked
/// from the menu stays (LANG-USER-1), any other is decided again from the new path.
pub fn lang_on_rename(
    current: LangType,
    picked_from_menu: bool,
    path: &str,
    langs: &Langs,
    stylers: Option<&Stylers>,
) -> LangType {
    if picked_from_menu {
        current
    } else {
        lang_from_path(path, langs, stylers)
    }
}

/// The language after a save (`Buffer.cpp:1712-1724`): plain text is refined from the whole
/// document, even when plain text was picked from the menu; any other language stays. A save
/// under a new name first goes through [`lang_on_rename`] (`setFileName`, `:1712`).
pub fn lang_on_save<'a>(current: LangType, document: impl IntoIterator<Item = &'a u8>) -> LangType {
    match current {
        LangType::Text => detect_language(document.into_iter().copied()),
        lang => lang,
    }
}
