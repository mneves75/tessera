//! View › Show Symbol: the mark Scintilla draws at each line break (docs/spec/06-commands.md,
//! VIEW-SYM-1).

use crate::doc::Eol;

/// Every break of `text` (Tessera's LF text, one `\n` per break) with its own ending: the one in
/// `exceptions` (`Format::exceptions`, ascending by offset) where there is one, else `mode`
/// (`Format::eol`; Unix when the document had no break). Scintilla draws the bytes each line
/// really ends with (`SCI_SETVIEWEOL`, `ScintillaEditView.h:428-430`), not the document's mode.
pub fn eol_marks(text: &str, mode: Option<Eol>, exceptions: &[(usize, Eol)]) -> Vec<(usize, Eol)> {
    let mode = mode.unwrap_or(Eol::Unix);
    let mut exceptions = exceptions.iter().peekable();
    text.match_indices('\n')
        .map(|(offset, _)| {
            while exceptions.next_if(|&&(at, _)| at < offset).is_some() {}
            let ending = match exceptions.next_if(|&&(at, _)| at == offset) {
                Some(&(_, ending)) => ending,
                None => mode,
            };
            (offset, ending)
        })
        .collect()
}

/// The mark's text: the names of the control characters a break holds, as Scintilla's
/// representations name them (`scintilla/src/PositionCache.cxx:713`): CR, LF, or both, apart, so
/// each is drawn as its own label (`setCRLF` sets one representation each,
/// `ScintillaEditView.cpp:1690-1699`).
pub fn eol_label(eol: Eol) -> &'static str {
    match eol {
        Eol::Windows => "CR LF",
        Eol::Mac => "CR",
        Eol::Unix => "LF",
    }
}

/// `g_ccUniEolChars` (`ScintillaEditView.cpp:208-277`): C0 and C1 control characters and the
/// Unicode line ends, each as itself, its abbreviation and its code point (the `npcMode`
/// columns), by code point.
pub const CC_UNI_EOL: [(&str, &str, &str); 64] = [
    ("\u{0000}", "NUL", "U+0000"),
    ("\u{0001}", "SOH", "U+0001"),
    ("\u{0002}", "STX", "U+0002"),
    ("\u{0003}", "ETX", "U+0003"),
    ("\u{0004}", "EOT", "U+0004"),
    ("\u{0005}", "ENQ", "U+0005"),
    ("\u{0006}", "ACK", "U+0006"),
    ("\u{0007}", "BEL", "U+0007"),
    ("\u{0008}", "BS", "U+0008"),
    ("\u{000B}", "VT", "U+000B"),
    ("\u{000C}", "FF", "U+000C"),
    ("\u{000E}", "SO", "U+000E"),
    ("\u{000F}", "SI", "U+000F"),
    ("\u{0010}", "DLE", "U+0010"),
    ("\u{0011}", "DC1", "U+0011"),
    ("\u{0012}", "DC2", "U+0012"),
    ("\u{0013}", "DC3", "U+0013"),
    ("\u{0014}", "DC4", "U+0014"),
    ("\u{0015}", "NAK", "U+0015"),
    ("\u{0016}", "SYN", "U+0016"),
    ("\u{0017}", "ETB", "U+0017"),
    ("\u{0018}", "CAN", "U+0018"),
    ("\u{0019}", "EM", "U+0019"),
    ("\u{001A}", "SUB", "U+001A"),
    ("\u{001B}", "ESC", "U+001B"),
    ("\u{001C}", "FS", "U+001C"),
    ("\u{001D}", "GS", "U+001D"),
    ("\u{001E}", "RS", "U+001E"),
    ("\u{001F}", "US", "U+001F"),
    ("\u{007F}", "DEL", "U+007F"),
    ("\u{0080}", "PAD", "U+0080"),
    ("\u{0081}", "HOP", "U+0081"),
    ("\u{0082}", "BPH", "U+0082"),
    ("\u{0083}", "NBH", "U+0083"),
    ("\u{0084}", "IND", "U+0084"),
    ("\u{0085}", "NEL", "U+0085"),
    ("\u{0086}", "SSA", "U+0086"),
    ("\u{0087}", "ESA", "U+0087"),
    ("\u{0088}", "HTS", "U+0088"),
    ("\u{0089}", "HTJ", "U+0089"),
    ("\u{008A}", "VTS", "U+008A"),
    ("\u{008B}", "PLD", "U+008B"),
    ("\u{008C}", "PLU", "U+008C"),
    ("\u{008D}", "RI", "U+008D"),
    ("\u{008E}", "SS2", "U+008E"),
    ("\u{008F}", "SS3", "U+008F"),
    ("\u{0090}", "DCS", "U+0090"),
    ("\u{0091}", "PU1", "U+0091"),
    ("\u{0092}", "PU2", "U+0092"),
    ("\u{0093}", "STS", "U+0093"),
    ("\u{0094}", "CCH", "U+0094"),
    ("\u{0095}", "MW", "U+0095"),
    ("\u{0096}", "SPA", "U+0096"),
    ("\u{0097}", "EPA", "U+0097"),
    ("\u{0098}", "SOS", "U+0098"),
    ("\u{0099}", "SGCI", "U+0099"),
    ("\u{009A}", "SCI", "U+009A"),
    ("\u{009B}", "CSI", "U+009B"),
    ("\u{009C}", "ST", "U+009C"),
    ("\u{009D}", "OSC", "U+009D"),
    ("\u{009E}", "PM", "U+009E"),
    ("\u{009F}", "APC", "U+009F"),
    ("\u{2028}", "LS", "U+2028"),
    ("\u{2029}", "PS", "U+2029"),
];
/// `g_nonPrintingChars` (`ScintillaEditView.cpp:279-329`): the spaces, joiners and format marks
/// Show Non-Printing Characters names, each as itself, its abbreviation and its code point, by
/// code point.
pub const NON_PRINTING: [(&str, &str, &str); 49] = [
    ("\u{00A0}", "NBSP", "U+00A0"),
    ("\u{00AD}", "SHY", "U+00AD"),
    ("\u{061C}", "ALM", "U+061C"),
    ("\u{070F}", "SAM", "U+070F"),
    ("\u{1680}", "OSPM", "U+1680"),
    ("\u{180E}", "MVS", "U+180E"),
    ("\u{2000}", "NQSP", "U+2000"),
    ("\u{2001}", "MQSP", "U+2001"),
    ("\u{2002}", "ENSP", "U+2002"),
    ("\u{2003}", "EMSP", "U+2003"),
    ("\u{2004}", "3/MSP", "U+2004"),
    ("\u{2005}", "4/MSP", "U+2005"),
    ("\u{2006}", "6/MSP", "U+2006"),
    ("\u{2007}", "FSP", "U+2007"),
    ("\u{2008}", "PSP", "U+2008"),
    ("\u{2009}", "THSP", "U+2009"),
    ("\u{200A}", "HSP", "U+200A"),
    ("\u{200B}", "ZWSP", "U+200B"),
    ("\u{200C}", "ZWNJ", "U+200C"),
    ("\u{200D}", "ZWJ", "U+200D"),
    ("\u{200E}", "LRM", "U+200E"),
    ("\u{200F}", "RLM", "U+200F"),
    ("\u{202A}", "LRE", "U+202A"),
    ("\u{202B}", "RLE", "U+202B"),
    ("\u{202C}", "PDF", "U+202C"),
    ("\u{202D}", "LRO", "U+202D"),
    ("\u{202E}", "RLO", "U+202E"),
    ("\u{202F}", "NNBSP", "U+202F"),
    ("\u{205F}", "MMSP", "U+205F"),
    ("\u{2060}", "WJ", "U+2060"),
    ("\u{2061}", "(FA)", "U+2061"),
    ("\u{2062}", "(IT)", "U+2062"),
    ("\u{2063}", "(IS)", "U+2063"),
    ("\u{2064}", "(IP)", "U+2064"),
    ("\u{2066}", "LRI", "U+2066"),
    ("\u{2067}", "RLI", "U+2067"),
    ("\u{2068}", "FSI", "U+2068"),
    ("\u{2069}", "PDI", "U+2069"),
    ("\u{206A}", "ISS", "U+206A"),
    ("\u{206B}", "ASS", "U+206B"),
    ("\u{206C}", "IAFS", "U+206C"),
    ("\u{206D}", "AAFS", "U+206D"),
    ("\u{206E}", "NADS", "U+206E"),
    ("\u{206F}", "NODS", "U+206F"),
    ("\u{3000}", "IDSP", "U+3000"),
    ("\u{FEFF}", "ZWNBSP", "U+FEFF"),
    ("\u{FFF9}", "IAA", "U+FFF9"),
    ("\u{FFFA}", "IAS", "U+FFFA"),
    ("\u{FFFB}", "IAT", "U+FFFB"),
];

/// How Scintilla draws a character under Notepad++'s representations (VIEW-NPC-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawn {
    /// The font's own glyph: no representation.
    Glyph,
    /// Nothing: a zero-width space, plain (`showCcUniEol(false)`, `ScintillaEditView.cpp:3449-3454`).
    Hidden,
    /// A representation in a blob (`SCI_SETREPRESENTATION`): the character itself, its
    /// abbreviation or its code point, as `npcMode` says.
    Label(&'static str),
}

/// `npcMode` (`Parameters.h:932-933`): which column of the tables a representation shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NpcMode {
    Identity,
    #[default]
    Abbreviation,
    Codepoint,
}

impl NpcMode {
    /// `getRangeDefaultAttribute(element, "npcMode", identity, codepoint, …)`
    /// (`Parameters.cpp:7324-7327`): a number outside 0..=2, or none, is the default.
    pub fn from_attribute(raw: Option<&str>) -> Self {
        match raw.and_then(|raw| raw.trim().parse::<i64>().ok()) {
            Some(0) => NpcMode::Identity,
            Some(2) => NpcMode::Codepoint,
            _ => NpcMode::Abbreviation,
        }
    }

    fn column(self, row: &(&'static str, &'static str, &'static str)) -> &'static str {
        match self {
            NpcMode::Identity => row.0,
            NpcMode::Abbreviation => row.1,
            NpcMode::Codepoint => row.2,
        }
    }
}

/// `config.xml`'s character view fields (`Parameters.cpp:7320-7333`): `npcShow`, `ccShow`,
/// `npcMode`, `npcIncludeCcUniEOL` and `npcCustomColor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Characters {
    pub npc: bool,
    pub cc_uni_eol: bool,
    pub mode: NpcMode,
    pub include_cc_uni_eol: bool,
    pub custom_colour: bool,
}

impl Characters {
    /// Notepad++'s defaults (`Parameters.h:931-936`, `_ccUniEolShow` true).
    pub const DEFAULT: Characters = Characters {
        npc: false,
        cc_uni_eol: true,
        mode: NpcMode::Abbreviation,
        include_cc_uni_eol: false,
        custom_colour: false,
    };
}

impl Default for Characters {
    fn default() -> Self {
        Characters::DEFAULT
    }
}

fn row(
    table: &'static [(&'static str, &'static str, &'static str)],
    c: char,
) -> Option<&'static (&'static str, &'static str, &'static str)> {
    table
        .binary_search_by_key(&c, |row| row.0.chars().next().unwrap_or('\0'))
        .ok()
        .map(|index| &table[index])
}

/// What Scintilla draws for `c` (`showNpc`, `showCcUniEol`, `ScintillaEditView.cpp:3395-3473`):
/// a non-printing character is its `npcMode` column while `npc` is on and its glyph otherwise; a
/// control character or Unicode EOL is its `npcMode` column with `npcIncludeCcUniEOL`, else its
/// abbreviation, while `cc_uni_eol` is on, and nothing otherwise; any other character is its
/// glyph.
pub fn drawn(c: char, view: &Characters) -> Drawn {
    if c.is_ascii() && !c.is_ascii_control() {
        return Drawn::Glyph;
    }
    if let Some(row) = row(&CC_UNI_EOL, c) {
        if !view.cc_uni_eol {
            return Drawn::Hidden;
        }
        let mode = if view.include_cc_uni_eol {
            view.mode
        } else {
            NpcMode::Abbreviation
        };
        return Drawn::Label(mode.column(row));
    }
    match row(&NON_PRINTING, c) {
        Some(row) if view.npc => Drawn::Label(view.mode.column(row)),
        _ => Drawn::Glyph,
    }
}

/// Whether `c`'s representation takes *Non-printing characters custom color*
/// (`setNpcAndCcUniEOL`, `ScintillaEditView.cpp:1703-1745`, called from `showNpc` and
/// `showCcUniEol` with `npcCustomColor`): a shown non-printing character, and a shown control
/// character or Unicode EOL with `npcIncludeCcUniEOL` too.
pub fn custom_coloured(c: char, view: &Characters) -> bool {
    if !view.custom_colour || c.is_ascii() && !c.is_ascii_control() {
        return false;
    }
    if row(&CC_UNI_EOL, c).is_some() {
        return view.cc_uni_eol && view.include_cc_uni_eol;
    }
    view.npc && row(&NON_PRINTING, c).is_some()
}

/// `eolMode` (`Parameters.h:929-930`, `setCRLF`, `ScintillaEditView.cpp:1656-1701`): the line-end
/// mark in a rounded box (`SC_REPRESENTATION_BLOB`) or as plain text, in *EOL custom color* or
/// the default colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EolLook {
    pub blob: bool,
    pub custom_colour: bool,
}

impl EolLook {
    /// `getRangeDefaultAttribute(element, "eolMode", plainText, roundedRectangleTextCustomColor,
    /// …)` (`Parameters.cpp:7315-7318`): 0 plain, 1 rounded (the default), 2 plain in the custom
    /// colour, 3 rounded in it; another number, or none, is the default.
    pub fn from_attribute(raw: Option<&str>) -> Self {
        let (blob, custom_colour) = match raw.and_then(|raw| raw.trim().parse::<i64>().ok()) {
            Some(0) => (false, false),
            Some(2) => (false, true),
            Some(3) => (true, true),
            _ => (true, false),
        };
        EolLook {
            blob,
            custom_colour,
        }
    }
}

/// Tessera's departure from Notepad++ (CFG-DEV-9): the label always drawn for a bidi control
/// (U+061C, U+200E, U+200F, U+202A-202E, U+2066-2069; its `g_nonPrintingChars` abbreviation) or
/// a Unicode tag character (U+E0000-E007F, "TAG"), whatever Show Non-Printing Characters says, so
/// text that reorders or hides itself cannot pass unseen (Trojan Source, CVE-2021-42574). The
/// one exception is drawn by the app: a tag of an RGI emoji tag sequence ([`in_emoji_tag_sequence`]).
pub fn always_shown(c: char) -> Option<&'static str> {
    match c {
        '\u{061C}'
        | '\u{200E}'
        | '\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}' => row(&NON_PRINTING, c).map(|row| row.1),
        '\u{E0000}'..='\u{E007F}' => Some("TAG"),
        _ => None,
    }
}

/// Whether the character at byte `offset` of `text` is a tag of an RGI emoji tag sequence, which
/// draws as one emoji: the black flag U+1F3F4, then `gbeng`, `gbsct` or `gbwls` spelled in tag
/// characters, then the cancel tag U+E007F (England, Scotland, Wales; Unicode's
/// `emoji-sequences.txt`, RGI_Emoji_Tag_Sequence, lists only these). Any other tag stays labelled
/// (CFG-DEV-9): a well-formed but unlisted code, such as `abcdef`, could carry hidden text.
pub fn in_emoji_tag_sequence(text: &str, offset: usize) -> bool {
    const BASE: char = '\u{1F3F4}';
    const CANCEL: char = '\u{E007F}';
    let spec = |c: char| ('\u{E0020}'..='\u{E007E}').contains(&c);
    let Some(at) = text.get(offset..).and_then(|rest| rest.chars().next()) else {
        return false;
    };
    if !spec(at) && at != CANCEL {
        return false;
    }
    // The tag spec runs from the base to the cancel tag, which must close it.
    let head = text[..offset].trim_end_matches(spec);
    if !head.ends_with(BASE) {
        return false;
    }
    let mut code = String::new();
    for c in text[head.len()..].chars() {
        if c == CANCEL {
            return RGI_TAG_SPECS.contains(&code.as_str());
        }
        if !spec(c) {
            return false;
        }
        code.push(char::from_u32(c as u32 - 0xE0000).unwrap_or('\0'));
    }
    false
}

/// The tag specs of the RGI emoji tag sequences (England, Scotland, Wales).
const RGI_TAG_SPECS: [&str; 3] = ["gbeng", "gbsct", "gbwls"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_break_takes_its_exception_or_the_mode() {
        // "a\r\nb\nc\rd" as M1 holds it: LF text, mode CRLF, two exceptions.
        let text = "a\nb\nc\nd";
        let marks = eol_marks(text, Some(Eol::Windows), &[(3, Eol::Unix), (5, Eol::Mac)]);
        assert_eq!(marks, [(1, Eol::Windows), (3, Eol::Unix), (5, Eol::Mac)]);
        let labels: Vec<_> = marks.iter().map(|&(_, eol)| eol_label(eol)).collect();
        assert_eq!(labels, ["CR LF", "LF", "CR"]);
    }

    #[test]
    fn no_break_no_mark_and_no_mode_is_unix() {
        assert!(eol_marks("abc", Some(Eol::Windows), &[]).is_empty());
        assert_eq!(eol_marks("a\n", None, &[]), [(1, Eol::Unix)]);
    }

    #[test]
    fn a_stale_exception_off_any_break_is_skipped() {
        // An exception whose offset is no longer a break does not shift the ones after it.
        assert_eq!(
            eol_marks(
                "ab\nc\n",
                Some(Eol::Unix),
                &[(1, Eol::Mac), (4, Eol::Windows)]
            ),
            [(2, Eol::Unix), (4, Eol::Windows)]
        );
    }

    fn shown(npc: bool, cc_uni_eol: bool) -> Characters {
        Characters {
            npc,
            cc_uni_eol,
            ..Characters::DEFAULT
        }
    }

    /// VIEW-NPC-3 (`showNpc`, `showCcUniEol`, `setNpcAndCcUniEOL`, `ScintillaEditView.cpp:
    /// 1703-1745`, `:3395-3473`): `npcMode` picks itself, the abbreviation or the code point for
    /// a non-printing character, and for a control character only with `npcIncludeCcUniEOL`;
    /// `npcCustomColor` colours the shown non-printing characters, and the controls only when
    /// included; a number out of range is the default.
    #[test]
    fn the_npc_mode_fields_choose_the_label_and_colour() {
        let mut view = Characters {
            npc: true,
            mode: NpcMode::from_attribute(Some("2")),
            ..Characters::DEFAULT
        };
        assert_eq!(drawn('\u{A0}', &view), Drawn::Label("U+00A0"));
        assert_eq!(drawn('\u{1}', &view), Drawn::Label("SOH"));
        view.include_cc_uni_eol = true;
        assert_eq!(drawn('\u{1}', &view), Drawn::Label("U+0001"));
        view.mode = NpcMode::from_attribute(Some("0"));
        assert_eq!(drawn('\u{200B}', &view), Drawn::Label("\u{200B}"));
        assert_eq!(drawn('\u{2028}', &view), Drawn::Label("\u{2028}"));
        assert_eq!(NpcMode::from_attribute(Some("3")), NpcMode::Abbreviation);
        assert_eq!(NpcMode::from_attribute(None), NpcMode::Abbreviation);
        assert!(!custom_coloured('\u{A0}', &view));
        view.custom_colour = true;
        assert!(custom_coloured('\u{A0}', &view));
        assert!(custom_coloured('\u{1}', &view));
        assert!(!custom_coloured('a', &view));
        view.include_cc_uni_eol = false;
        assert!(!custom_coloured('\u{1}', &view));
        view.npc = false;
        assert!(!custom_coloured('\u{A0}', &view));
    }

    /// VIEW-EOL-2 (`setCRLF`, `ScintillaEditView.cpp:1656-1701`): `eolMode` 0 to 3.
    #[test]
    fn the_eol_mode_chooses_box_and_colour() {
        let look = |raw| {
            let look = EolLook::from_attribute(raw);
            (look.blob, look.custom_colour)
        };
        assert_eq!(look(Some("0")), (false, false));
        assert_eq!(look(Some("1")), (true, false));
        assert_eq!(look(Some("2")), (false, true));
        assert_eq!(look(Some("3")), (true, true));
        assert_eq!(look(Some("4")), (true, false));
        assert_eq!(look(Some("x")), (true, false));
        assert_eq!(look(None), (true, false));
    }

    /// VIEW-NPC-1 (ScintillaEditView.cpp:208-329, :3395-3473): with Notepad++'s defaults (NPC off,
    /// CcUniEol on) NBSP is its glyph and SOH, NEL and LS their names; NPC on names NBSP and ZWSP;
    /// CcUniEol off hides the controls; tab, line feed and letters are glyphs either way.
    #[test]
    fn characters_are_drawn_as_notepad_plus_plus_represents_them() {
        assert_eq!(drawn('\u{A0}', &shown(false, true)), Drawn::Glyph);
        assert_eq!(drawn('\u{1}', &shown(false, true)), Drawn::Label("SOH"));
        assert_eq!(drawn('\u{85}', &shown(false, true)), Drawn::Label("NEL"));
        assert_eq!(drawn('\u{2028}', &shown(false, true)), Drawn::Label("LS"));
        assert_eq!(drawn('\u{7F}', &shown(false, true)), Drawn::Label("DEL"));
        assert_eq!(drawn('\u{9F}', &shown(false, true)), Drawn::Label("APC"));
        assert_eq!(drawn('\u{A0}', &shown(true, true)), Drawn::Label("NBSP"));
        assert_eq!(drawn('\u{200B}', &shown(true, false)), Drawn::Label("ZWSP"));
        assert_eq!(
            drawn('\u{2004}', &shown(true, false)),
            Drawn::Label("3/MSP")
        );
        assert_eq!(drawn('\u{1}', &shown(true, false)), Drawn::Hidden);
        assert_eq!(drawn('\u{2029}', &shown(false, false)), Drawn::Hidden);
        for c in ['\t', '\n', '\r', 'a', ' ', 'é', '\u{2800}'] {
            assert_eq!(drawn(c, &shown(true, true)), Drawn::Glyph, "{c:?}");
        }
        assert!(CC_UNI_EOL.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(NON_PRINTING.windows(2).all(|w| w[0].0 < w[1].0));
    }

    /// CFG-DEV-9: bidi controls and tag characters are labelled whatever the checks say; other
    /// characters have no such label.
    #[test]
    fn bidi_controls_and_tags_are_always_shown() {
        for (c, label) in [
            ('\u{202E}', "RLO"),
            ('\u{2066}', "LRI"),
            ('\u{2069}', "PDI"),
            ('\u{200F}', "RLM"),
            ('\u{061C}', "ALM"),
            ('\u{E0001}', "TAG"),
            ('\u{E0061}', "TAG"),
        ] {
            assert_eq!(always_shown(c), Some(label), "{c:?}");
        }
        for c in ['a', '\u{A0}', '\u{200B}', '\u{1}', '\u{E0100}'] {
            assert_eq!(always_shown(c), None, "{c:?}");
        }
    }

    /// CFG-DEV-9: the tags of the three RGI emoji tag sequences draw as the emoji (England,
    /// Scotland, Wales); a tag outside one, or in a sequence with a wrong base, no cancel tag, or
    /// any other tag spec, even a well-formed subdivision code such as `usca`, stays labelled.
    #[test]
    fn only_a_valid_emoji_tag_sequence_hides_its_tags() {
        fn tags(spec: &str) -> String {
            spec.chars()
                .map(|c| char::from_u32(0xE0000 + c as u32).expect("a tag"))
                .collect()
        }
        let cancel = '\u{E007F}';
        let in_sequence = |text: &str| -> Vec<bool> {
            text.char_indices()
                .filter(|(_, c)| ('\u{E0000}'..='\u{E007F}').contains(c))
                .map(|(offset, _)| in_emoji_tag_sequence(text, offset))
                .collect()
        };
        for spec in ["gbeng", "gbsct", "gbwls"] {
            let flag = format!("x\u{1F3F4}{}{cancel}y", tags(spec));
            assert!(in_sequence(&flag).iter().all(|&hid| hid), "{spec}");
            assert_eq!(in_sequence(&flag).len(), spec.len() + 1);
        }
        for text in [
            format!("a{}{cancel}", tags("gbsct")),
            format!("\u{1F600}{}{cancel}", tags("gbsct")),
            format!("\u{1F3F4}{}", tags("gbsct")),
            format!("\u{1F3F4}{}{cancel}", tags("hidden text")),
            format!("\u{1F3F4}{}{cancel}", tags("GBSCT")),
            format!("\u{1F3F4}{}{cancel}", tags("g")),
            format!("\u{1F3F4}{}{cancel}", tags("gbscotland")),
            format!("\u{1F3F4}{}{cancel}", tags("1bsct")),
            format!("\u{1F3F4}{}{cancel}", tags("abcdef")),
            format!("\u{1F3F4}{}{cancel}", tags("usca")),
            format!("\u{1F3F4}{}{cancel}", tags("gbsctx")),
            format!("\u{1F3F4}{cancel}"),
            format!("\u{1F3F4}\u{E0001}{}{cancel}", tags("gbsct")),
        ] {
            assert!(in_sequence(&text).iter().all(|&hid| !hid), "{text:?}");
        }
        let two = format!("{}{cancel}{}", tags("gb"), "\u{1F3F4}");
        assert!(in_sequence(&two).iter().all(|&hid| !hid));
        assert!(!in_emoji_tag_sequence("\u{1F3F4}", 0));
        assert!(!in_emoji_tag_sequence("ab", 1));
    }
}
