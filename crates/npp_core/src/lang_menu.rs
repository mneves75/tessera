//! The Language menu and the status bar's language text (chapter `docs/spec/02-formats/langs.md`,
//! LANG-MENU-1..4): which language a Language-menu command sets, which item is checked for a
//! buffer, and what the status bar names.

use crate::formats::langs::LangType;

/// `IDM_LANG_USER` and `IDM_LANG_USER_LIMIT` (`menuCmdID.h:581-582`).
pub const IDM_LANG_USER: u32 = 46180;
pub const IDM_LANG_USER_LIMIT: u32 = 46210;

/// What a Language-menu command sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A built-in language; [`LangType::User`] with no UDL name for "User-Defined" itself.
    Lang(LangType),
    /// The UDL at this index, in load order: the dynamic item `IDM_LANG_USER + 1 + index`.
    User(usize),
}

/// `Notepad_plus::menuID2LangType` (`Notepad_plus.cpp:4153-4352`), generated from it with each
/// command's value from `menuCmdID.h`. `langTypeToCommandID` (`Parameters.cpp:8548-8760`) is its
/// inverse but for `L_JS_EMBEDDED`, which shares `IDM_LANG_JS`.
const TABLE: [(&str, u32, LangType); 95] = [
    ("IDM_LANG_C", 46002, LangType::C),
    ("IDM_LANG_CPP", 46003, LangType::Cpp),
    ("IDM_LANG_JAVA", 46004, LangType::Java),
    ("IDM_LANG_CS", 46023, LangType::Cs),
    ("IDM_LANG_HTML", 46005, LangType::Html),
    ("IDM_LANG_XML", 46006, LangType::Xml),
    ("IDM_LANG_JS", 46007, LangType::Javascript),
    ("IDM_LANG_JSON", 46057, LangType::Json),
    ("IDM_LANG_JSON5", 46085, LangType::Json5),
    ("IDM_LANG_PHP", 46008, LangType::Php),
    ("IDM_LANG_ASP", 46009, LangType::Asp),
    ("IDM_LANG_JSP", 46055, LangType::Jsp),
    ("IDM_LANG_CSS", 46010, LangType::Css),
    ("IDM_LANG_LUA", 46024, LangType::Lua),
    ("IDM_LANG_PERL", 46013, LangType::Perl),
    ("IDM_LANG_PYTHON", 46012, LangType::Python),
    ("IDM_LANG_PASCAL", 46011, LangType::Pascal),
    ("IDM_LANG_BATCH", 46022, LangType::Batch),
    ("IDM_LANG_OBJC", 46014, LangType::Objc),
    ("IDM_LANG_VB", 46021, LangType::Vb),
    ("IDM_LANG_SQL", 46020, LangType::Sql),
    ("IDM_LANG_MSSQL", 46086, LangType::Mssql),
    ("IDM_LANG_ASCII", 46015, LangType::Ascii),
    ("IDM_LANG_TEXT", 46016, LangType::Text),
    ("IDM_LANG_RC", 46017, LangType::Rc),
    ("IDM_LANG_MAKEFILE", 46018, LangType::Makefile),
    ("IDM_LANG_INI", 46019, LangType::Ini),
    ("IDM_LANG_TEX", 46025, LangType::Tex),
    ("IDM_LANG_FORTRAN", 46026, LangType::Fortran),
    ("IDM_LANG_FORTRAN_77", 46058, LangType::Fortran77),
    ("IDM_LANG_BASH", 46027, LangType::Bash),
    ("IDM_LANG_FLASH", 46028, LangType::Flash),
    ("IDM_LANG_NSIS", 46029, LangType::Nsis),
    ("IDM_LANG_TCL", 46030, LangType::Tcl),
    ("IDM_LANG_LISP", 46031, LangType::Lisp),
    ("IDM_LANG_SCHEME", 46032, LangType::Scheme),
    ("IDM_LANG_ASM", 46033, LangType::Asm),
    ("IDM_LANG_DIFF", 46034, LangType::Diff),
    ("IDM_LANG_PROPS", 46035, LangType::Props),
    ("IDM_LANG_PS", 46036, LangType::Ps),
    ("IDM_LANG_RUBY", 46037, LangType::Ruby),
    ("IDM_LANG_SMALLTALK", 46038, LangType::Smalltalk),
    ("IDM_LANG_VHDL", 46039, LangType::Vhdl),
    ("IDM_LANG_KIX", 46041, LangType::Kix),
    ("IDM_LANG_CAML", 46040, LangType::Caml),
    ("IDM_LANG_ADA", 46042, LangType::Ada),
    ("IDM_LANG_VERILOG", 46043, LangType::Verilog),
    ("IDM_LANG_MATLAB", 46045, LangType::Matlab),
    ("IDM_LANG_HASKELL", 46046, LangType::Haskell),
    ("IDM_LANG_AU3", 46044, LangType::Au3),
    ("IDM_LANG_INNO", 46047, LangType::Inno),
    ("IDM_LANG_CMAKE", 46048, LangType::Cmake),
    ("IDM_LANG_YAML", 46049, LangType::Yaml),
    ("IDM_LANG_COBOL", 46050, LangType::Cobol),
    ("IDM_LANG_D", 46051, LangType::D),
    ("IDM_LANG_GUI4CLI", 46052, LangType::Gui4cli),
    ("IDM_LANG_POWERSHELL", 46053, LangType::Powershell),
    ("IDM_LANG_R", 46054, LangType::R),
    ("IDM_LANG_COFFEESCRIPT", 46056, LangType::Coffeescript),
    ("IDM_LANG_BAANC", 46059, LangType::Baanc),
    ("IDM_LANG_SREC", 46060, LangType::Srec),
    ("IDM_LANG_IHEX", 46061, LangType::Ihex),
    ("IDM_LANG_TEHEX", 46062, LangType::Tehex),
    ("IDM_LANG_SWIFT", 46063, LangType::Swift),
    ("IDM_LANG_ASN1", 46064, LangType::Asn1),
    ("IDM_LANG_AVS", 46065, LangType::Avs),
    ("IDM_LANG_BLITZBASIC", 46066, LangType::Blitzbasic),
    ("IDM_LANG_PUREBASIC", 46067, LangType::Purebasic),
    ("IDM_LANG_FREEBASIC", 46068, LangType::Freebasic),
    ("IDM_LANG_CSOUND", 46069, LangType::Csound),
    ("IDM_LANG_ERLANG", 46070, LangType::Erlang),
    ("IDM_LANG_ESCRIPT", 46071, LangType::Escript),
    ("IDM_LANG_FORTH", 46072, LangType::Forth),
    ("IDM_LANG_LATEX", 46073, LangType::Latex),
    ("IDM_LANG_MMIXAL", 46074, LangType::Mmixal),
    ("IDM_LANG_NIM", 46075, LangType::Nim),
    ("IDM_LANG_NNCRONTAB", 46076, LangType::Nncrontab),
    ("IDM_LANG_OSCRIPT", 46077, LangType::Oscript),
    ("IDM_LANG_REBOL", 46078, LangType::Rebol),
    ("IDM_LANG_REGISTRY", 46079, LangType::Registry),
    ("IDM_LANG_RUST", 46080, LangType::Rust),
    ("IDM_LANG_SPICE", 46081, LangType::Spice),
    ("IDM_LANG_TXT2TAGS", 46082, LangType::Txt2tags),
    ("IDM_LANG_VISUALPROLOG", 46083, LangType::Visualprolog),
    ("IDM_LANG_TYPESCRIPT", 46084, LangType::Typescript),
    ("IDM_LANG_GDSCRIPT", 46087, LangType::Gdscript),
    ("IDM_LANG_HOLLYWOOD", 46088, LangType::Hollywood),
    ("IDM_LANG_GOLANG", 46089, LangType::Golang),
    ("IDM_LANG_RAKU", 46090, LangType::Raku),
    ("IDM_LANG_TOML", 46091, LangType::Toml),
    ("IDM_LANG_SAS", 46092, LangType::Sas),
    ("IDM_LANG_ERRORLIST", 46093, LangType::Errorlist),
    ("IDM_LANG_ESCSEQ", 46094, LangType::Escseq),
    ("IDM_LANG_STTXT", 46095, LangType::Sttxt),
    ("IDM_LANG_USER", 46180, LangType::User),
];

/// The language a command sets (LANG-MENU-1, -2). External lexers have none: Tessera has no
/// `IDM_LANG_EXTERNAL` items.
pub fn pick(command: u32) -> Option<Pick> {
    if let Some((_, _, lang)) = TABLE.iter().find(|(_, value, _)| *value == command) {
        return Some(Pick::Lang(*lang));
    }
    // NppCommands.cpp:4312: strictly below the limit.
    (IDM_LANG_USER < command && command < IDM_LANG_USER_LIMIT)
        .then(|| Pick::User((command - IDM_LANG_USER - 1) as usize))
}

/// The Language-menu item for a language (LANG-MENU-3): `None` for the search results.
pub fn command_for(lang: LangType) -> Option<u32> {
    let lang = if lang == LangType::JsEmbedded {
        LangType::Javascript
    } else {
        lang
    };
    TABLE
        .iter()
        .find(|(_, _, row)| *row == lang)
        .map(|(_, value, _)| *value)
}

/// The item checked for a buffer (LANG-MENU-3, `checkLangsMenu`, `Notepad_plus.cpp:2978-3009`):
/// `user_name` is its UDL name, `udls` the loaded UDL names in load order. The search for a UDL
/// item runs to `IDM_LANG_USER_LIMIT` inclusive and compares with `lstrcmp`.
pub fn checked(lang: LangType, user_name: &str, udls: &[&str]) -> Option<u32> {
    if lang == LangType::User && !user_name.is_empty() {
        let last = (IDM_LANG_USER_LIMIT - IDM_LANG_USER) as usize;
        if let Some(index) = udls.iter().take(last).position(|name| *name == user_name) {
            return Some(IDM_LANG_USER + 1 + index as u32);
        }
    }
    command_for(lang)
}

/// The status bar's language text (LANG-MENU-4): `getLangDesc(lang, false)`
/// (`Notepad_plus.cpp:3010-3036`), as `setLangStatus` calls it (`:3255`).
pub fn status_text(lang: LangType, user_name: &str) -> String {
    let mut text = lang.long_name().to_owned();
    if lang == LangType::User && !user_name.is_empty() {
        text.push_str(" - ");
        text.push_str(user_name);
    }
    text
}

/// The Language menu's text for a language, as a session stores it (LANG-SESSION-1,
/// `getLangFromMenu`, `Notepad_plus.cpp:7387-7404`): the UDL's name for a UDL.
pub fn session_text(lang: LangType, user_name: &str) -> String {
    if lang == LangType::User && !user_name.is_empty() {
        return user_name.to_owned();
    }
    command_for(lang)
        .and_then(menu_label)
        .unwrap_or_default()
        .to_owned()
}

/// The built-in language whose Language menu text `text` is (LANG-SESSION-1); `None` for a UDL's
/// name or an unknown text, which the caller looks up among its UDLs or keeps as plain text.
pub fn from_session_text(text: &str) -> Option<LangType> {
    TABLE
        .iter()
        .filter(|(_, _, lang)| *lang != LangType::User)
        .find(|(_, value, _)| menu_label(*value) == Some(text))
        .map(|(_, _, lang)| *lang)
}

/// The Language menu's shape from `config.xml`'s `langsExcluded` (`Parameters.cpp:6575-6712`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    /// `langMenuCompact`: letters as submenus, the menu Notepad++ keeps by default
    /// (`Notepad_plus.cpp:279-281`).
    pub compact: bool,
    /// The excluded languages' commands, removed from the menu (`Notepad_plus.cpp:637-647`).
    pub excluded: Vec<u32>,
}

impl Default for Shape {
    fn default() -> Self {
        Shape {
            compact: true,
            excluded: Vec::new(),
        }
    }
}

impl Shape {
    /// From `gr0`..`gr12`, each the bits of eight `LangType`s in order (`:6608-6710`), and
    /// `langMenuCompact`.
    pub fn new(groups: [u8; 13], compact: bool) -> Shape {
        let excluded = (0..13 * 8)
            .filter(|bit| groups[bit / 8] & (1 << (bit % 8)) != 0)
            .filter_map(|bit| LangType::ALL.get(bit).copied())
            .filter_map(command_for)
            .collect();
        Shape { compact, excluded }
    }

    /// Whether the menu leaves out the item `value`.
    pub fn excludes(&self, value: u32) -> bool {
        self.excluded.contains(&value)
    }
}

/// The label the generated menu bar gives `value`.
fn menu_label(value: u32) -> Option<&'static str> {
    fn find(entries: &'static [crate::menu::MenuEntry], value: u32) -> Option<&'static str> {
        entries.iter().find_map(|entry| match entry {
            crate::menu::MenuEntry::Popup(_, items) => find(items, value),
            crate::menu::MenuEntry::Item(label, id) if id.value == value => Some(*label),
            _ => None,
        })
    }
    find(crate::menu::MAIN_MENU, value)
}

#[cfg(test)]
mod tests;
