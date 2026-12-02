//! The lexer setup of `ScintillaEditView::defineDocType` (`ScintillaEditView.cpp:1750-2187`) as
//! the calls it makes, in order (chapter `docs/spec/02-formats/stylers.md`, STYLE-LEX-1..6). The
//! app performs them on its Lexilla lexer and [`crate::view_style::ViewStyles`] reads the style
//! ones. Checked against the goldens the archived extract records (ADR 0017,
//! `tests/lexer_setup.rs`).
//!
//! Left out, as they send no setup message: the indicator styles (`:1765-1814`), the fold margin
//! (`:1834-1835`), the isCJK code page (`:1816-1827`), tab settings and indentation guides
//! (`:2174-2186`).

use crate::formats::langs::{LangType, Langs, NB_LIST};
use crate::formats::stylers::{COLORSTYLE_ALL, Colour, STYLE_NOT_USED, Style, Stylers};
use crate::udl::{STYLE_NAMES, UserLang};

/// One step of the setup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// `setSpecialStyle`: a style as sent, after `setStyle`'s global override where the setup
    /// calls `setStyle` (STYLE-OVR-1).
    Style(Style),
    /// `SCI_STYLECLEARALL`.
    ClearAll,
    /// `setLexerFromLangID` (`:2331-2339`): Lexilla's `CreateLexer` with this name, then
    /// `SCI_SETILEXER`.
    Lexer(&'static str),
    /// `SCI_SETKEYWORDS` on Scintilla keyword set `set`. `None` is a null list: `getWordList` of a
    /// language `langs.xml` does not have.
    Keywords { set: usize, words: Option<String> },
    /// `SCI_SETPROPERTY`.
    Property { key: String, value: String },
    /// `populateSubStyleKeywords` (`:1508-1522`): `SCI_ALLOCATESUBSTYLES` on `base` for as many
    /// substyles as `identifiers` has, then `SCI_SETIDENTIFIERS` on the answer's low byte plus
    /// `i` for each.
    SubStyles { base: u8, identifiers: Vec<String> },
    /// `SCI_STYLESETEOLFILLED` on, for this style.
    EolFilled(u8),
    /// `SCI_STYLESETVISIBLE`.
    Visible { style: u8, visible: bool },
    /// `SCI_SETWORDCHARS`.
    WordChars(&'static str),
}

pub const STYLE_DEFAULT: i32 = 32;
const STYLE_LINENUMBER: i32 = 33;
const STYLE_BRACELIGHT: i32 = 34;
const STYLE_BRACEBAD: i32 = 35;
const STYLE_INDENTGUIDE: i32 = 37;

// `MISC/Common/NppConstants.h:259-275`.
const LANG_INDEX_INSTR: usize = 0;
const LANG_INDEX_INSTR2: usize = 1;
const LANG_INDEX_TYPE: usize = 2;
const LANG_INDEX_TYPE2: usize = 3;
const LANG_INDEX_TYPE3: usize = 4;
const LANG_INDEX_TYPE4: usize = 5;
const LANG_INDEX_TYPE5: usize = 6;
const LANG_INDEX_TYPE6: usize = 7;
const LANG_INDEX_TYPE7: usize = 8;
const LANG_INDEX_SUBSTYLE1: usize = 9;
const LANG_INDEX_SUBSTYLE5: usize = 13;

// `ScintillaEditView.h:70-80`: `LIST_n` is slot `LANG_INDEX_INSTR + n`.
const LIST_NONE: u16 = 0;
const fn lists(n: u16) -> u16 {
    (1 << n) - 1
}

// Lexilla's `SciLexer.h`.
const SCE_H_TAG: u8 = 1;
const SCE_H_ATTRIBUTE: u8 = 3;
const SCE_HJ_DEFAULT: i32 = 41;
const SCE_HJ_COMMENT: i32 = 42;
const SCE_HJ_COMMENTLINE: i32 = 43;
const SCE_HJ_COMMENTDOC: i32 = 44;
const SCE_HJ_NUMBER: i32 = 45;
const SCE_HJ_WORD: i32 = 46;
const SCE_HJ_KEYWORD: i32 = 47;
const SCE_HJ_DOUBLESTRING: i32 = 48;
const SCE_HJ_SINGLESTRING: i32 = 49;
const SCE_HJ_SYMBOLS: i32 = 50;
const SCE_HJ_REGEX: i32 = 52;
const SCE_HJ_TEMPLATELITERAL: u8 = 53;
const SCE_HJA_TEMPLATELITERAL: u8 = 68;
const SCE_HPHP_DEFAULT: u8 = 118;
const SCE_HPHP_WORD: u8 = 121;
const SCE_HPHP_COMMENT: u8 = 124;
const SCE_HB_WORD: u8 = 74;
const SCE_HBA_DEFAULT: u8 = 81;
const SCE_C_DEFAULT: i32 = 0;
const SCE_C_COMMENT: i32 = 1;
const SCE_C_COMMENTLINE: i32 = 2;
const SCE_C_COMMENTDOC: i32 = 3;
const SCE_C_NUMBER: i32 = 4;
const SCE_C_WORD: i32 = 5;
const SCE_C_STRING: i32 = 6;
const SCE_C_CHARACTER: i32 = 7;
const SCE_C_OPERATOR: i32 = 10;
const SCE_C_IDENTIFIER: i32 = 11;
const SCE_C_REGEX: i32 = 14;
const SCE_LUA_IDENTIFIER: u8 = 11;
const SCE_PROPS_SECTION: u8 = 2;
const SCE_SH_IDENTIFIER: u8 = 8;
const SCE_SH_SCALAR: u8 = 9;
const SCE_P_IDENTIFIER: u8 = 11;
const SCE_GD_IDENTIFIER: u8 = 11;
const SCE_RB_POD: u8 = 3;
const SCE_BAAN_STRINGEOL: u8 = 9;
const SCE_CSOUND_STRINGEOL: u8 = 15;
const SCE_ERR_ESCSEQ: u8 = 23;
const SCE_ERR_ESCSEQ_UNKNOWN: u8 = 24;
const SCE_ESCSEQ_IDENTIFIER: u8 = 171;
const SCE_ESCSEQ_UNKNOWN: u8 = 172;

/// `ScintillaViewParams::_ccUniEolShow` at Notepad++'s default (`Parameters.h:1001`).
const CC_UNI_EOL_SHOW: bool = true;

const FOLD: [(&str, &str); 3] = [("fold", "1"), ("fold.compact", "0"), ("fold.comment", "1")];
const FOLD_CPP: [(&str, &str); 5] = [
    ("fold", "1"),
    ("fold.compact", "0"),
    ("fold.comment", "1"),
    ("fold.cpp.comment.explicit", "0"),
    ("fold.preprocessor", "1"),
];

/// The `config.xml` values `defineDocType` reads besides the styles: the global override and
/// `MISC`'s `backSlashIsEscapeCharacterForSql` (`Parameters.cpp:7012`, `Parameters.h:786`; on by
/// default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub over: GlobalOverride,
    pub sql_backslash_escapes: bool,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            over: GlobalOverride::default(),
            sql_backslash_escapes: true,
        }
    }
}

impl Params {
    pub fn from_config(config: &crate::formats::config::Config) -> Params {
        Params {
            over: GlobalOverride::from_config(config),
            sql_backslash_escapes: config.value("MISC", Some("backSlashIsEscapeCharacterForSql"))
                != Some("no"),
        }
    }
}

/// `GlobalOverride` (`Parameters.h:355-366`): which of the *Global override* widget's parts
/// `setStyle` lays over every style, from `config.xml`'s `globalOverride` (`Parameters.cpp:
/// 6771-6781`). All off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlobalOverride {
    pub fg: bool,
    pub bg: bool,
    pub font: bool,
    pub font_size: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl GlobalOverride {
    pub fn from_config(config: &crate::formats::config::Config) -> GlobalOverride {
        let on = |attr| config.value("globalOverride", Some(attr)) == Some("yes");
        GlobalOverride {
            fg: on("fg"),
            bg: on("bg"),
            font: on("font"),
            font_size: on("fontSize"),
            bold: on("bold"),
            italic: on("italic"),
            underline: on("underline"),
        }
    }

    /// `isEnable`.
    fn is_enable(&self) -> bool {
        self.fg
            || self.bg
            || self.font
            || self.font_size
            || self.bold
            || self.italic
            || self.underline
    }

    /// `setStyle` (`ScintillaEditView.cpp:896-968`): `style` with `global`'s enabled parts. A
    /// colour the global widget leaves transparent drops the style's own, except on
    /// `STYLE_DEFAULT`, which keeps its colour; the font style bits apply only when the global
    /// widget has a font style.
    pub fn apply(&self, mut style: Style, global: &Style) -> Style {
        const FOREGROUND: i32 = 1;
        const BACKGROUND: i32 = 2;
        if !self.is_enable() {
            return style;
        }
        for (enabled, bit) in [(self.fg, FOREGROUND), (self.bg, BACKGROUND)] {
            if !enabled {
                continue;
            }
            if global.colour_style & bit != 0 {
                style.colour_style |= bit;
                if bit == FOREGROUND {
                    style.fg = global.fg;
                } else {
                    style.bg = global.bg;
                }
            } else if style.id == STYLE_DEFAULT {
                style.colour_style |= bit;
            } else {
                style.colour_style &= !bit;
            }
        }
        if self.font
            && let Some(face) = global.font_name.as_deref().filter(|face| !face.is_empty())
        {
            style.font_name = Some(face.to_owned());
        }
        if self.font_size && global.font_size > 0 {
            style.font_size = global.font_size;
        }
        if global.font_style != STYLE_NOT_USED {
            for (enabled, bit) in [(self.bold, 1), (self.italic, 2), (self.underline, 4)] {
                if enabled {
                    if global.font_style & bit != 0 {
                        style.font_style |= bit;
                    } else {
                        style.font_style &= !bit;
                    }
                }
            }
        }
        style
    }
}

/// The calls `defineDocType(lang)` makes with `langs` and `stylers` loaded and `params` set.
/// `user` is the buffer's user-defined language, for [`LangType::User`] only.
pub fn define_doc_type(
    lang: LangType,
    langs: &Langs,
    stylers: &Stylers,
    user: Option<&UserLang>,
    params: Params,
) -> Vec<Call> {
    let mut setup = Setup {
        langs,
        stylers,
        user,
        params,
        calls: Vec::new(),
    };
    setup.define_doc_type(lang);
    setup.calls
}

/// A language's word table as `makeStyle` fills it: the style's own keywords by class.
type OwnWords = [Option<String>; NB_LIST];

struct Setup<'a> {
    langs: &'a Langs,
    stylers: &'a Stylers,
    user: Option<&'a UserLang>,
    params: Params,
    calls: Vec<Call>,
}

impl Setup<'_> {
    /// `setStyle`: the style under the global override (STYLE-OVR-1). `getMiscStylerArray`'s
    /// *Global override* is the widget of that name.
    fn set_style(&mut self, style: Style) {
        let style = match self
            .stylers
            .widgets
            .iter()
            .find(|widget| widget.name == "Global override")
        {
            Some(global) => self.params.over.apply(style, global),
            None => style,
        };
        self.calls.push(Call::Style(style));
    }

    fn define_doc_type(&mut self, lang: LangType) {
        use LangType as L;
        // :1752-1759
        if let Some(default) = self.widget(STYLE_DEFAULT) {
            let mut default = default.clone();
            default.colour_style = COLORSTYLE_ALL;
            self.set_style(default);
        }
        self.calls.push(Call::ClearAll);

        // :1837-2150
        match lang {
            L::C | L::Cpp | L::Java | L::Rc | L::Cs | L::Flash | L::Swift | L::Golang => {
                self.cpp(lang);
            }
            L::JsEmbedded | L::Javascript => self.js(),
            L::Tcl => self.tcl(),
            L::Objc => self.objc(lang),
            L::Php | L::Asp | L::Jsp | L::Html | L::Xml => self.xml(lang),
            L::Json => self.json(false),
            L::Json5 => self.json(true),
            L::Css => self.lexer(L::Css, lists(2) | 1 << 4 | 1 << 6, None),
            L::Lua => self.lexer(L::Lua, lists(8), Some((SCE_LUA_IDENTIFIER, 4))),
            L::Makefile => self.lexer(L::Makefile, LIST_NONE, None),
            L::Ini | L::Props => {
                // setPropsLexer (ScintillaEditView.h:760-764)
                self.lexer(lang, LIST_NONE, None);
                self.calls.push(Call::EolFilled(SCE_PROPS_SECTION));
            }
            L::User => self.user(),
            L::Ascii => self.nfo(),
            L::Sql => {
                self.lexer(L::Sql, lists(2) | 1 << 4, None);
                // `setSqlLexer` (`ScintillaEditView.h:775-779`).
                let value = if self.params.sql_backslash_escapes {
                    "1"
                } else {
                    "0"
                };
                self.property("sql.backslash.escapes", value);
            }
            L::Mssql => self.lexer(L::Mssql, lists(6), None),
            L::Vb => self.lexer(L::Vb, lists(1), None),
            L::Pascal => {
                self.lexer(L::Pascal, lists(1), None);
                self.property("fold.preprocessor", "1");
            }
            L::Perl => self.lexer(L::Perl, lists(1), None),
            L::Python => {
                self.lexer(L::Python, lists(2), Some((SCE_P_IDENTIFIER, 8)));
                self.property("fold.quotes.python", "1");
                self.property("lexer.python.decorator.attributes", "1");
                self.property("lexer.python.identifier.attributes", "1");
            }
            L::Batch => self.lexer(L::Batch, lists(1), None),
            L::Tex => {
                for set in 0..4 {
                    self.keywords(set, Some(String::new()));
                }
                self.lexer(L::Tex, LIST_NONE, None);
            }
            L::Nsis => self.lexer(L::Nsis, lists(4), None),
            L::Bash => self.bash(),
            L::Fortran => self.lexer(L::Fortran, lists(3), None),
            L::Fortran77 => self.lexer(L::Fortran77, lists(3), None),
            L::Lisp => self.lexer(L::Lisp, lists(2), None),
            L::Scheme => self.lexer(L::Scheme, lists(2), None),
            L::Asm => {
                self.lexer(L::Asm, lists(8), None);
                self.property("fold.asm.syntax.based", "1");
                self.property("fold.asm.comment.multiline", "1");
                self.property("fold.asm.comment.explicit", "1");
            }
            L::Diff => self.lexer(L::Diff, LIST_NONE, None),
            L::Ps => self.lexer(L::Ps, lists(4), None),
            L::Ruby => {
                self.lexer(L::Ruby, lists(1), None);
                self.calls.push(Call::EolFilled(SCE_RB_POD));
            }
            L::Smalltalk => self.lexer(L::Smalltalk, lists(1), None),
            L::Vhdl => self.lexer(L::Vhdl, lists(7), None),
            L::Kix => self.lexer(L::Kix, lists(3), None),
            L::Caml => self.lexer(L::Caml, lists(3), None),
            L::Ada => self.lexer(L::Ada, lists(1), None),
            L::Verilog => {
                self.lexer(L::Verilog, lists(2), None);
                self.property("fold.preprocessor", "1");
            }
            L::Au3 => {
                self.lexer(L::Au3, lists(7), None);
                self.property("fold.preprocessor", "1");
            }
            L::Matlab => self.lexer(L::Matlab, lists(1), None),
            L::Haskell => self.lexer(L::Haskell, lists(1), None),
            L::Inno => self.lexer(L::Inno, lists(6), None),
            L::Cmake => self.lexer(L::Cmake, lists(3), None),
            L::Yaml => self.lexer(L::Yaml, lists(1), None),
            L::Cobol => self.lexer(L::Cobol, lists(3), None),
            L::Gui4cli => self.lexer(L::Gui4cli, lists(5), None),
            L::D => self.lexer(L::D, lists(7), None),
            L::Powershell => self.lexer(L::Powershell, lists(6), None),
            L::R => {
                self.lexer(L::R, lists(3), None);
                self.property("lexer.r.escape.sequence", "1");
            }
            L::Coffeescript => self.lexer(L::Coffeescript, lists(4), None),
            L::Baanc => {
                self.lexer(L::Baanc, lists(9), None);
                self.property("lexer.baan.styling.within.preprocessor", "1");
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$:",
                ));
                self.property("fold.preprocessor", "1");
                self.property("fold.baan.syntax.based", "1");
                self.property("fold.baan.keywords.based", "1");
                self.property("fold.baan.sections", "1");
                self.property("fold.baan.inner.level", "1");
                self.calls.push(Call::EolFilled(SCE_BAAN_STRINGEOL));
            }
            L::Srec => self.lexer(L::Srec, LIST_NONE, None),
            L::Ihex => self.lexer(L::Ihex, LIST_NONE, None),
            L::Tehex => self.lexer(L::Tehex, LIST_NONE, None),
            L::Asn1 => self.lexer(L::Asn1, lists(4), None),
            L::Avs => {
                self.lexer(L::Avs, lists(6), None);
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_#",
                ));
            }
            L::Blitzbasic => self.lexer(L::Blitzbasic, lists(4), None),
            L::Purebasic => self.lexer(L::Purebasic, lists(4), None),
            L::Freebasic => self.lexer(L::Freebasic, lists(4), None),
            L::Csound => {
                self.lexer(L::Csound, lists(3), None);
                self.calls.push(Call::EolFilled(SCE_CSOUND_STRINGEOL));
            }
            L::Erlang => self.lexer(L::Erlang, lists(6), None),
            L::Escript => self.lexer(L::Escript, lists(3), None),
            L::Forth => {
                self.lexer(L::Forth, lists(6), None);
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789%-",
                ));
            }
            L::Latex => self.lexer(L::Latex, LIST_NONE, None),
            L::Mmixal => self.lexer(L::Mmixal, lists(3), None),
            L::Nim => self.lexer(L::Nim, lists(1), None),
            L::Nncrontab => {
                self.lexer(L::Nncrontab, lists(3), None);
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789%-",
                ));
            }
            L::Oscript => {
                self.lexer(L::Oscript, lists(6), None);
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$",
                ));
            }
            L::Rebol => {
                self.lexer(L::Rebol, lists(7), None);
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789?!.'+-*&|=_~",
                ));
            }
            L::Registry => self.lexer(L::Registry, LIST_NONE, None),
            L::Rust => {
                self.lexer(L::Rust, lists(7), None);
                self.calls.push(Call::WordChars(
                    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_#",
                ));
            }
            L::Spice => self.lexer(L::Spice, lists(3), None),
            L::Txt2tags => self.lexer(L::Txt2tags, LIST_NONE, None),
            L::Visualprolog => self.lexer(L::Visualprolog, lists(4), None),
            L::Typescript => self.typescript(),
            L::Gdscript => {
                self.lexer(L::Gdscript, lists(2), Some((SCE_GD_IDENTIFIER, 8)));
                self.property("lexer.gdscript.keywords2.no.sub.identifiers", "1");
                self.property("lexer.gdscript.whinge.level", "1");
            }
            L::Hollywood => self.lexer(L::Hollywood, lists(4), None),
            L::Raku => {
                self.lexer(L::Raku, lists(7), None);
                self.property("fold.raku.comment.multiline", "1");
                self.property("fold.raku.comment.pod", "1");
            }
            L::Toml => self.lexer(L::Toml, lists(1), None),
            L::Sas => self.lexer(L::Sas, lists(4), None),
            L::Errorlist => {
                self.lexer(L::Errorlist, LIST_NONE, None);
                for style in [SCE_ERR_ESCSEQ, SCE_ERR_ESCSEQ_UNKNOWN] {
                    self.calls.push(Call::Visible {
                        style,
                        visible: CC_UNI_EOL_SHOW,
                    });
                }
                self.property("lexer.errorlist.value.separate", "0");
                self.property("lexer.errorlist.escape.sequences", "1");
            }
            L::Escseq => {
                self.lexer(L::Escseq, LIST_NONE, None);
                for style in [SCE_ESCSEQ_IDENTIFIER, SCE_ESCSEQ_UNKNOWN] {
                    self.calls.push(Call::Visible {
                        style,
                        visible: CC_UNI_EOL_SHOW,
                    });
                }
                self.property("lexer.escseq.colour.text", "1");
            }
            L::Sttxt => {
                self.lexer(L::Sttxt, lists(6), None);
                for (key, value) in FOLD {
                    self.property(key, value);
                }
                self.property("fold.preprocessor", "1");
            }
            // :2143-2149: plain text and every type without a case, the search results among them
            // (their panel calls setSearchResultLexer, ScintillaEditView.h:1107-1116).
            L::Text | L::SearchResult => self.lexer_from_lang(L::Text),
        }

        // :2153-2172
        // `STYLE_LINENUMBER` goes through `setSpecialStyle`, past the override (:2169-2173).
        for id in [
            STYLE_INDENTGUIDE,
            STYLE_BRACELIGHT,
            STYLE_BRACEBAD,
            STYLE_LINENUMBER,
        ] {
            if let Some(style) = self.widget(id).cloned() {
                if id == STYLE_LINENUMBER {
                    self.calls.push(Call::Style(style));
                } else {
                    self.set_style(style);
                }
            }
        }
    }

    /// `StyleArray::findByID` on the widget styles (`Parameters.h:392-397`).
    fn widget(&self, id: i32) -> Option<&Style> {
        self.stylers.widgets.iter().find(|s| s.id == id)
    }

    /// `getWordList` (`Parameters.h:1445-1450`): the first language of that type's list, `None`
    /// when `langs.xml` has no such language.
    fn word_list(&self, lang: LangType, index: usize) -> Option<&str> {
        self.langs
            .languages
            .iter()
            .find(|l| l.lang == lang)
            .map(|l| l.keywords[index].as_str())
    }

    /// `concatToBuildKeywordList` (`:3614-3621`, STYLE-LEX-4).
    fn concat(&self, own: &Option<String>, lang: LangType, index: usize) -> String {
        let mut words = own.clone().unwrap_or_default();
        words.push(' ');
        words.push_str(self.word_list(lang, index).unwrap_or(""));
        words
    }

    fn keywords(&mut self, set: usize, words: Option<String>) {
        self.calls.push(Call::Keywords { set, words });
    }

    fn property(&mut self, key: &str, value: &str) {
        self.calls.push(Call::Property {
            key: key.to_owned(),
            value: value.to_owned(),
        });
    }

    /// `setLexerFromLangID` (`:2331-2339`).
    fn lexer_from_lang(&mut self, lang: LangType) {
        self.calls.push(Call::Lexer(lang.lexer_id()));
    }

    /// `makeStyle` (`:1587-1602`): every style of the language's `<LexerType>`, and the own
    /// keywords of each style that has a keyword class, a later style of a class replacing an
    /// earlier one.
    fn make_style(&mut self, lang: LangType) -> OwnWords {
        let mut own: OwnWords = Default::default();
        if let Some(lexer) = self.stylers.lexer(lang.lang_name()) {
            for style in lexer.styles.clone() {
                self.set_style(style.clone());
                if let Some(class) = style.keyword_class
                    && !style.keywords.is_empty()
                {
                    own[class] = Some(style.keywords.clone());
                }
            }
        }
        own
    }

    /// `setKeywords` (`:1503-1507`): slot `index` to set `index`.
    fn set_keywords(&mut self, lang: LangType, own: &OwnWords, index: usize) {
        let words = self.concat(&own[index], lang, index);
        self.keywords(index, Some(words));
    }

    /// `populateSubStyleKeywords` (`:1508-1522`).
    fn substyles(&mut self, lang: LangType, base: u8, count: usize, first: usize, own: &OwnWords) {
        let identifiers = (first..first + count)
            .map(|slot| self.concat(&own[slot], lang, slot))
            .collect();
        self.calls.push(Call::SubStyles { base, identifiers });
    }

    /// `setLexer` (`:1524-1585`): the slots `lists` names go to the set of the same number.
    fn lexer(&mut self, lang: LangType, lists: u16, substyles: Option<(u8, usize)>) {
        self.lexer_from_lang(lang);
        let own = self.make_style(lang);
        for index in LANG_INDEX_INSTR..=LANG_INDEX_TYPE7 {
            if lists & (1 << index) != 0 {
                self.set_keywords(lang, &own, index);
            }
        }
        if let Some((base, count)) = substyles {
            self.substyles(lang, base, count, LANG_INDEX_SUBSTYLE1, &own);
        }
        for (key, value) in FOLD {
            self.property(key, value);
        }
    }

    /// The doxygen list: `getWordList(L_CPP, LANG_INDEX_TYPE2)`.
    fn doxygen(&self) -> Option<String> {
        self.word_list(LangType::Cpp, LANG_INDEX_TYPE2)
            .map(str::to_owned)
    }

    /// `setCppLexer` (`:1242-1293`).
    fn cpp(&mut self, lang: LangType) {
        self.lexer_from_lang(LangType::Cpp);
        if lang == LangType::Golang {
            self.property("lexer.cpp.backquoted.strings", "1");
        }
        if lang != LangType::Rc
            && let Some(doxygen) = self.doxygen()
        {
            self.keywords(2, Some(doxygen));
        }
        let own = self.make_style(lang);
        for (set, index) in [
            (0, LANG_INDEX_INSTR),
            (1, LANG_INDEX_TYPE),
            (3, LANG_INDEX_INSTR2),
        ] {
            let words = self.concat(&own[index], lang, index);
            self.keywords(set, Some(words));
        }
        self.substyles(lang, SCE_C_IDENTIFIER as u8, 8, LANG_INDEX_SUBSTYLE1, &own);
        for (key, value) in FOLD_CPP {
            self.property(key, value);
        }
        self.property("lexer.cpp.track.preprocessor", "0");
    }

    /// `setJsLexer` (`:1295-1372`).
    fn js(&mut self) {
        use LangType as L;
        let doxygen = self.doxygen();
        self.lexer_from_lang(L::Javascript);
        let own = self.make_style(L::Javascript);
        if let Some(doxygen) = doxygen {
            self.keywords(2, Some(doxygen));
        }
        if let Some(styler) = self.stylers.lexer(L::Javascript.lang_name()) {
            // :1302-1325 The new js styler: its styles once more, then the lists.
            for style in styler.styles.clone() {
                self.set_style(style);
            }
            for (set, index) in [
                (0, LANG_INDEX_INSTR),
                (1, LANG_INDEX_TYPE),
                (3, LANG_INDEX_INSTR2),
            ] {
                let words = self.concat(&own[index], L::Javascript, index);
                self.keywords(set, Some(words));
            }
            self.substyles(
                L::Javascript,
                SCE_C_IDENTIFIER as u8,
                8,
                LANG_INDEX_SUBSTYLE1,
                &own,
            );
        } else {
            // :1326-1362 The embedded styles under C++ IDs. Upstream's second makeStyle shares
            // the first's word table, which is empty here: no `javascript.js` styler.
            if let Some(old) = self.stylers.lexer(L::JsEmbedded.lang_name()) {
                for style in old.styles.clone().iter() {
                    let mut style = style.clone();
                    style.id = match style.id {
                        SCE_HJ_DEFAULT => SCE_C_DEFAULT,
                        SCE_HJ_WORD => SCE_C_IDENTIFIER,
                        SCE_HJ_SYMBOLS => SCE_C_OPERATOR,
                        SCE_HJ_COMMENT => SCE_C_COMMENT,
                        SCE_HJ_COMMENTLINE => SCE_C_COMMENTLINE,
                        SCE_HJ_COMMENTDOC => SCE_C_COMMENTDOC,
                        SCE_HJ_NUMBER => SCE_C_NUMBER,
                        SCE_HJ_KEYWORD => SCE_C_WORD,
                        SCE_HJ_DOUBLESTRING => SCE_C_STRING,
                        SCE_HJ_SINGLESTRING => SCE_C_CHARACTER,
                        SCE_HJ_REGEX => SCE_C_REGEX,
                        id => id,
                    };
                    self.set_style(style);
                }
            }
            for style in [
                SCE_C_DEFAULT,
                SCE_C_COMMENTLINE,
                SCE_C_COMMENT,
                SCE_C_COMMENTDOC,
            ] {
                self.calls.push(Call::EolFilled(style as u8));
            }
            let own = self.make_style(L::JsEmbedded);
            let words = self.concat(&own[LANG_INDEX_INSTR], L::JsEmbedded, LANG_INDEX_INSTR);
            self.keywords(0, Some(words));
        }
        for (key, value) in FOLD_CPP {
            self.property(key, value);
        }
        self.property("lexer.cpp.track.preprocessor", "0");
        self.property("lexer.cpp.backquoted.strings", "1");
        self.property("lexer.cpp.backquoted.strings", "2");
    }

    /// `setTclLexer` (`:1374-1435`): slots to sets 0, 2, 1, 3, 4…8.
    fn tcl(&mut self) {
        self.lexer_from_lang(LangType::Tcl);
        let own = self.make_style(LangType::Tcl);
        for (set, index) in [
            (0, LANG_INDEX_INSTR),
            (1, LANG_INDEX_TYPE),
            (2, LANG_INDEX_INSTR2),
            (3, LANG_INDEX_TYPE2),
            (4, LANG_INDEX_TYPE3),
            (5, LANG_INDEX_TYPE4),
            (6, LANG_INDEX_TYPE5),
            (7, LANG_INDEX_TYPE6),
            (8, LANG_INDEX_TYPE7),
        ] {
            let words = self.concat(&own[index], LangType::Tcl, index);
            self.keywords(set, Some(words));
        }
    }

    /// `setObjCLexer` (`:1437-1470`).
    fn objc(&mut self, lang: LangType) {
        self.lexer_from_lang(LangType::Objc);
        let own = self.make_style(lang);
        let instrs = self.concat(&own[LANG_INDEX_INSTR], lang, LANG_INDEX_INSTR);
        let directive = self.concat(&own[LANG_INDEX_INSTR2], lang, LANG_INDEX_INSTR2);
        let types = self.concat(&own[LANG_INDEX_TYPE], lang, LANG_INDEX_TYPE);
        let qualifier = self.concat(&own[LANG_INDEX_TYPE2], lang, LANG_INDEX_TYPE2);
        let doxygen = self.doxygen();
        self.keywords(0, Some(instrs));
        self.keywords(1, Some(types));
        self.keywords(2, doxygen);
        self.keywords(3, Some(directive));
        self.keywords(4, Some(qualifier));
        for (key, value) in FOLD_CPP {
            self.property(key, value);
        }
    }

    /// `setTypeScriptLexer` (`:1472-1501`).
    fn typescript(&mut self) {
        let doxygen = self.doxygen();
        self.lexer_from_lang(LangType::Typescript);
        if let Some(doxygen) = doxygen {
            self.keywords(2, Some(doxygen));
        }
        let own = self.make_style(LangType::Typescript);
        let instrs = self.concat(
            &own[LANG_INDEX_INSTR],
            LangType::Typescript,
            LANG_INDEX_INSTR,
        );
        let types = self.concat(&own[LANG_INDEX_TYPE], LangType::Typescript, LANG_INDEX_TYPE);
        self.keywords(0, Some(instrs));
        self.keywords(1, Some(types));
        self.substyles(
            LangType::Typescript,
            SCE_C_IDENTIFIER as u8,
            8,
            LANG_INDEX_SUBSTYLE1,
            &own,
        );
        for (key, value) in FOLD_CPP {
            self.property(key, value);
        }
        self.property("lexer.cpp.track.preprocessor", "0");
        self.property("lexer.cpp.backquoted.strings", "1");
    }

    /// `setXmlLexer` (`:971-1004`).
    fn xml(&mut self, lang: LangType) {
        use LangType as L;
        if lang == L::Xml {
            self.lexer_from_lang(L::Xml);
            let own = self.make_style(lang);
            let words = self.concat(&own[LANG_INDEX_INSTR], L::Xml, LANG_INDEX_INSTR);
            self.keywords(5, Some(words));
            self.substyles(lang, SCE_H_ATTRIBUTE, 8, LANG_INDEX_SUBSTYLE1, &own);
            self.property("lexer.xml.allow.scripts", "0");
        } else {
            self.lexer_from_lang(L::Html);
            // setHTMLLexer (:1006-1023)
            let own = self.make_style(L::Html);
            let tags = self.concat(&own[LANG_INDEX_INSTR], L::Html, LANG_INDEX_INSTR);
            self.keywords(0, Some(tags));
            let doctype = self.concat(&own[LANG_INDEX_INSTR2], L::Html, LANG_INDEX_INSTR2);
            self.keywords(5, Some(doctype));
            self.substyles(L::Html, SCE_H_TAG, 4, LANG_INDEX_SUBSTYLE1, &own);
            self.substyles(L::Html, SCE_H_ATTRIBUTE, 4, LANG_INDEX_SUBSTYLE5, &own);
            // setEmbeddedJSLexer (:1025-1043)
            let own = self.make_style(L::JsEmbedded);
            let words = self.concat(&own[LANG_INDEX_INSTR], L::JsEmbedded, LANG_INDEX_INSTR);
            self.keywords(1, Some(words));
            self.substyles(
                L::JsEmbedded,
                SCE_HJ_WORD as u8,
                8,
                LANG_INDEX_SUBSTYLE1,
                &own,
            );
            for style in [
                SCE_HJ_DEFAULT as u8,
                SCE_HJ_COMMENT as u8,
                SCE_HJ_COMMENTDOC as u8,
                SCE_HJ_TEMPLATELITERAL,
                SCE_HJA_TEMPLATELITERAL,
            ] {
                self.calls.push(Call::EolFilled(style));
            }
            // setEmbeddedPhpLexer (:1066-1079)
            let own = self.make_style(L::Php);
            let words = self.concat(&own[LANG_INDEX_INSTR], L::Php, LANG_INDEX_INSTR);
            self.keywords(4, Some(words));
            self.substyles(L::Php, SCE_HPHP_WORD, 8, LANG_INDEX_SUBSTYLE1, &own);
            self.calls.push(Call::EolFilled(SCE_HPHP_DEFAULT));
            self.calls.push(Call::EolFilled(SCE_HPHP_COMMENT));
            // setEmbeddedAspLexer (:1081-1094): keywords from VB's list.
            let own = self.make_style(L::Asp);
            self.property("asp.default.language", "2");
            let words = self.concat(&own[LANG_INDEX_INSTR], L::Vb, LANG_INDEX_INSTR);
            self.keywords(2, Some(words));
            self.substyles(L::Asp, SCE_HB_WORD, 8, LANG_INDEX_SUBSTYLE1, &own);
            self.calls.push(Call::EolFilled(SCE_HBA_DEFAULT));
        }
        for (key, value) in [
            ("fold", "1"),
            ("fold.compact", "0"),
            ("fold.html", "1"),
            ("fold.hypertext.comment", "1"),
        ] {
            self.property(key, value);
        }
    }

    /// `setJsonLexer` (`:1045-1064`): json5 has json's styles and lists.
    fn json(&mut self, json5: bool) {
        use LangType as L;
        self.lexer_from_lang(if json5 { L::Json5 } else { L::Json });
        let own = self.make_style(L::Json);
        let words = self.concat(&own[LANG_INDEX_INSTR], L::Json, LANG_INDEX_INSTR);
        let words2 = self.concat(&own[LANG_INDEX_INSTR2], L::Json, LANG_INDEX_INSTR2);
        self.keywords(0, Some(words));
        self.keywords(1, Some(words2));
        self.property("fold", "1");
        self.property("fold.compact", "0");
        self.property("lexer.json.escape.sequence", "1");
        if json5 {
            self.property("lexer.json.allow.comments", "1");
        }
    }

    /// `setBashLexer` (ScintillaEditView.h:776-786).
    fn bash(&mut self) {
        self.lexer_from_lang(LangType::Bash);
        let own = self.make_style(LangType::Bash);
        self.set_keywords(LangType::Bash, &own, LANG_INDEX_INSTR);
        self.substyles(
            LangType::Bash,
            SCE_SH_IDENTIFIER,
            4,
            LANG_INDEX_SUBSTYLE1,
            &own,
        );
        self.substyles(LangType::Bash, SCE_SH_SCALAR, 4, LANG_INDEX_SUBSTYLE5, &own);
        for (key, value) in FOLD {
            self.property(key, value);
        }
    }

    /// `setUserLexer` (`:1096-1208`) with the buffer's UDL, as the `L_USER` case resolves it
    /// (`:1880-1886`). `userDefine.udlName` and `userDefine.currentBufferID` (`:1185-1189`) are
    /// pointers in Notepad++; the lexilla crate sets them, one key per document.
    fn user(&mut self) {
        self.lexer_from_lang(LangType::User);
        let Some(udl) = self.user else {
            return;
        };
        let flag = |on: bool| if on { "1" } else { "0" };
        self.property("fold", "1");
        self.property("userDefine.isCaseIgnored", flag(udl.case_ignored));
        self.property(
            "userDefine.allowFoldOfComments",
            flag(udl.allow_fold_of_comments),
        );
        self.property("userDefine.foldCompact", flag(udl.fold_compact));
        for (i, prefix) in udl.prefix.iter().enumerate() {
            self.property(
                &format!("userDefine.prefixKeywords{}", i + 1),
                flag(*prefix),
            );
        }
        let mut set = 0;
        for (i, list) in udl.lists.iter().enumerate() {
            match LEXER_MAPPER.iter().find(|(index, _)| *index == i) {
                Some((_, key)) => self.property(key, list),
                None => {
                    self.keywords(set, Some(unquote(list)));
                    set += 1;
                }
            }
        }
        self.property("userDefine.forcePureLC", &udl.force_pure_lc.to_string());
        self.property(
            "userDefine.decimalSeparator",
            &udl.decimal_separator.to_string(),
        );
        // No UDL style is STYLE_NOT_USED (:1193): udl::read gives every one an id of 0-23.
        for style in &udl.styles {
            self.property(
                &format!("userDefine.nesting.{:02}", style.id),
                &style.nesting.to_string(),
            );
            self.set_style(Style {
                id: i32::from(style.id),
                name: STYLE_NAMES[usize::from(style.id)].to_owned(),
                fg: colorref(style.fg),
                bg: colorref(style.bg),
                colour_style: style.color_style,
                font_name: Some(style.font_name.clone()).filter(|f| !f.is_empty()),
                font_style: style.font_style,
                font_size: style.font_size,
                nesting: 0,
                keyword_class: None,
                keywords: String::new(),
            });
        }
    }

    /// The `L_ASCII` case (`:1888-1922`, STYLE-VIEW-5): a style on `STYLE_DEFAULT`, then
    /// `SCI_STYLECLEARALL`. No lexer is created: the view keeps the one it had.
    fn nfo(&mut self) {
        let mut nfo = Style {
            id: STYLE_DEFAULT,
            name: String::new(),
            fg: Colour::NOT_SET,
            bg: Colour::NOT_SET,
            colour_style: COLORSTYLE_ALL,
            font_name: Some("Lucida Console".to_owned()),
            font_style: STYLE_NOT_USED,
            font_size: 10,
            nesting: 0,
            keyword_class: None,
            keywords: String::new(),
        };
        if let Some(default) = self.stylers.lexer("nfo").and_then(|l| l.style("DEFAULT")) {
            nfo.fg = default.fg;
            nfo.bg = default.bg;
            if let Some(face) = default.font_name.as_deref().filter(|f| !f.is_empty()) {
                nfo.font_name = Some(face.to_owned());
                if default.font_size != STYLE_NOT_USED {
                    nfo.font_size = default.font_size;
                }
                if default.font_style != STYLE_NOT_USED {
                    nfo.font_style = default.font_style;
                }
            }
            nfo.colour_style = default.colour_style;
        }
        self.calls.push(Call::Style(nfo));
        self.calls.push(Call::ClearAll);
    }
}

/// `GlobalMappers::setLexerMapper` (`UserDefineDialog.h:227-239`): the lists sent as properties,
/// by `SCE_USER_KWLIST_*` index.
const LEXER_MAPPER: [(usize, &str); 13] = [
    (0, "userDefine.comments"),
    (27, "userDefine.delimiters"),
    (8, "userDefine.operators1"),
    (1, "userDefine.numberPrefix1"),
    (2, "userDefine.numberPrefix2"),
    (3, "userDefine.numberExtras1"),
    (4, "userDefine.numberExtras2"),
    (5, "userDefine.numberSuffix1"),
    (6, "userDefine.numberSuffix2"),
    (7, "userDefine.numberRange"),
    (10, "userDefine.foldersInCode1Open"),
    (11, "userDefine.foldersInCode1Middle"),
    (12, "userDefine.foldersInCode1Close"),
];

/// A UDL colour, `0xRRGGBB` with `strtol`'s high byte, as the `COLORREF` `StyleArray::addStyler`
/// makes of it (`Parameters.cpp:5463-5525`): red and blue swapped, the high byte kept.
fn colorref(rgb: u32) -> Colour {
    Colour((rgb & 0xFF00_FF00) | ((rgb >> 16) & 0xFF) | ((rgb & 0xFF) << 16))
}

/// The quoting of a list sent as a keyword set (`:1129-1177`). Quotes group words; inside a
/// group a run of spaces between two non-space characters becomes one `\v` (double quotes) or
/// `\b` (single), and other spaces are dropped; `\` escapes `"`, `'` and itself.
///
/// Bytes compare as MSVC's signed `char`, so inside a group a byte of 0x80 or more counts as a
/// space. `nonWSFound` is set once and never reset (`:1133`). The `max_char` bound (`:1135`) never
/// binds: the output is never longer than the list, which `udl::read` keeps under `max_char`.
fn unquote(list: &str) -> String {
    let bytes = list.as_bytes();
    let at = |j: usize| bytes.get(j).map_or(0, |b| *b as i8);
    let space = b' ' as i8;
    let mut out = Vec::with_capacity(bytes.len());
    let (mut double, mut single, mut non_ws_found) = (false, false, false);
    let mut j = 0;
    while j < bytes.len() {
        let c = bytes[j];
        if !single && c == b'"' {
            double = !double;
        } else if !double && c == b'\'' {
            single = !single;
        } else if c == b'\\' && matches!(bytes.get(j + 1), Some(b'"' | b'\'' | b'\\')) {
            j += 1;
            out.push(bytes[j]);
        } else if double || single {
            if c as i8 > space {
                out.push(c);
                non_ws_found = true;
            } else if non_ws_found
                && bytes[j - 1] != b'"'
                && bytes.get(j + 1) != Some(&b'"')
                && at(j + 1) > space
            {
                out.push(if double { 0x0B } else { 0x08 });
            }
        } else {
            out.push(c);
        }
        j += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests;
