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
/// representations name them (`scintilla/src/PositionCache.cxx:713`): CR, LF, or both.
pub fn eol_label(eol: Eol) -> &'static str {
    match eol {
        Eol::Windows => "CRLF",
        Eol::Mac => "CR",
        Eol::Unix => "LF",
    }
}

/// `g_ccUniEolChars` (`ScintillaEditView.cpp:208-277`): C0 and C1 control characters and the
/// Unicode line ends, each with its abbreviation, by code point.
pub const CC_UNI_EOL: [(char, &str); 64] = [
    ('\u{0000}', "NUL"),
    ('\u{0001}', "SOH"),
    ('\u{0002}', "STX"),
    ('\u{0003}', "ETX"),
    ('\u{0004}', "EOT"),
    ('\u{0005}', "ENQ"),
    ('\u{0006}', "ACK"),
    ('\u{0007}', "BEL"),
    ('\u{0008}', "BS"),
    ('\u{000B}', "VT"),
    ('\u{000C}', "FF"),
    ('\u{000E}', "SO"),
    ('\u{000F}', "SI"),
    ('\u{0010}', "DLE"),
    ('\u{0011}', "DC1"),
    ('\u{0012}', "DC2"),
    ('\u{0013}', "DC3"),
    ('\u{0014}', "DC4"),
    ('\u{0015}', "NAK"),
    ('\u{0016}', "SYN"),
    ('\u{0017}', "ETB"),
    ('\u{0018}', "CAN"),
    ('\u{0019}', "EM"),
    ('\u{001A}', "SUB"),
    ('\u{001B}', "ESC"),
    ('\u{001C}', "FS"),
    ('\u{001D}', "GS"),
    ('\u{001E}', "RS"),
    ('\u{001F}', "US"),
    ('\u{007F}', "DEL"),
    ('\u{0080}', "PAD"),
    ('\u{0081}', "HOP"),
    ('\u{0082}', "BPH"),
    ('\u{0083}', "NBH"),
    ('\u{0084}', "IND"),
    ('\u{0085}', "NEL"),
    ('\u{0086}', "SSA"),
    ('\u{0087}', "ESA"),
    ('\u{0088}', "HTS"),
    ('\u{0089}', "HTJ"),
    ('\u{008A}', "VTS"),
    ('\u{008B}', "PLD"),
    ('\u{008C}', "PLU"),
    ('\u{008D}', "RI"),
    ('\u{008E}', "SS2"),
    ('\u{008F}', "SS3"),
    ('\u{0090}', "DCS"),
    ('\u{0091}', "PU1"),
    ('\u{0092}', "PU2"),
    ('\u{0093}', "STS"),
    ('\u{0094}', "CCH"),
    ('\u{0095}', "MW"),
    ('\u{0096}', "SPA"),
    ('\u{0097}', "EPA"),
    ('\u{0098}', "SOS"),
    ('\u{0099}', "SGCI"),
    ('\u{009A}', "SCI"),
    ('\u{009B}', "CSI"),
    ('\u{009C}', "ST"),
    ('\u{009D}', "OSC"),
    ('\u{009E}', "PM"),
    ('\u{009F}', "APC"),
    ('\u{2028}', "LS"),
    ('\u{2029}', "PS"),
];
/// `g_nonPrintingChars` (`ScintillaEditView.cpp:279-329`): the spaces, joiners and format marks
/// Show Non-Printing Characters names, each with its abbreviation, by code point.
pub const NON_PRINTING: [(char, &str); 49] = [
    ('\u{00A0}', "NBSP"),
    ('\u{00AD}', "SHY"),
    ('\u{061C}', "ALM"),
    ('\u{070F}', "SAM"),
    ('\u{1680}', "OSPM"),
    ('\u{180E}', "MVS"),
    ('\u{2000}', "NQSP"),
    ('\u{2001}', "MQSP"),
    ('\u{2002}', "ENSP"),
    ('\u{2003}', "EMSP"),
    ('\u{2004}', "3/MSP"),
    ('\u{2005}', "4/MSP"),
    ('\u{2006}', "6/MSP"),
    ('\u{2007}', "FSP"),
    ('\u{2008}', "PSP"),
    ('\u{2009}', "THSP"),
    ('\u{200A}', "HSP"),
    ('\u{200B}', "ZWSP"),
    ('\u{200C}', "ZWNJ"),
    ('\u{200D}', "ZWJ"),
    ('\u{200E}', "LRM"),
    ('\u{200F}', "RLM"),
    ('\u{202A}', "LRE"),
    ('\u{202B}', "RLE"),
    ('\u{202C}', "PDF"),
    ('\u{202D}', "LRO"),
    ('\u{202E}', "RLO"),
    ('\u{202F}', "NNBSP"),
    ('\u{205F}', "MMSP"),
    ('\u{2060}', "WJ"),
    ('\u{2061}', "(FA)"),
    ('\u{2062}', "(IT)"),
    ('\u{2063}', "(IS)"),
    ('\u{2064}', "(IP)"),
    ('\u{2066}', "LRI"),
    ('\u{2067}', "RLI"),
    ('\u{2068}', "FSI"),
    ('\u{2069}', "PDI"),
    ('\u{206A}', "ISS"),
    ('\u{206B}', "ASS"),
    ('\u{206C}', "IAFS"),
    ('\u{206D}', "AAFS"),
    ('\u{206E}', "NADS"),
    ('\u{206F}', "NODS"),
    ('\u{3000}', "IDSP"),
    ('\u{FEFF}', "ZWNBSP"),
    ('\u{FFF9}', "IAA"),
    ('\u{FFFA}', "IAS"),
    ('\u{FFFB}', "IAT"),
];

/// How Scintilla draws a character under Notepad++'s representations (VIEW-NPC-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawn {
    /// The font's own glyph: no representation.
    Glyph,
    /// Nothing: a zero-width space, plain (`showCcUniEol(false)`, `ScintillaEditView.cpp:3449-3454`).
    Hidden,
    /// The abbreviation in a blob (`SCI_SETREPRESENTATION`, `npcMode` abbreviation, the default
    /// of `Parameters.h:933`).
    Label(&'static str),
}

/// What Scintilla draws for `c` with Show Non-Printing Characters `npc` and Show Control
/// Characters & Unicode EOL `cc_uni_eol` (`showNpc`, `showCcUniEol`,
/// `ScintillaEditView.cpp:3395-3473`): a non-printing character is its abbreviation while `npc`
/// is on and its glyph otherwise; a control character or Unicode EOL is its abbreviation while
/// `cc_uni_eol` is on and nothing otherwise; any other character is its glyph.
pub fn drawn(c: char, npc: bool, cc_uni_eol: bool) -> Drawn {
    let find = |table: &[(char, &'static str)]| {
        table
            .binary_search_by_key(&c, |&(at, _)| at)
            .ok()
            .map(|index| table[index].1)
    };
    if c.is_ascii() && !c.is_ascii_control() {
        return Drawn::Glyph;
    }
    if let Some(label) = find(&CC_UNI_EOL) {
        return if cc_uni_eol {
            Drawn::Label(label)
        } else {
            Drawn::Hidden
        };
    }
    match find(&NON_PRINTING) {
        Some(label) if npc => Drawn::Label(label),
        _ => Drawn::Glyph,
    }
}

/// Tessera's departure from Notepad++ (CFG-DEV-9): the label always drawn for a bidi control
/// (U+061C, U+200E, U+200F, U+202A-202E, U+2066-2069; its `g_nonPrintingChars` abbreviation) or
/// a Unicode tag character (U+E0000-E007F, "TAG"), whatever Show Non-Printing Characters says, so
/// text that reorders or hides itself cannot pass unseen (Trojan Source, CVE-2021-42574).
pub fn always_shown(c: char) -> Option<&'static str> {
    match c {
        '\u{061C}'
        | '\u{200E}'
        | '\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}' => {
            let index = NON_PRINTING.binary_search_by_key(&c, |&(at, _)| at).ok()?;
            Some(NON_PRINTING[index].1)
        }
        '\u{E0000}'..='\u{E007F}' => Some("TAG"),
        _ => None,
    }
}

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
        assert_eq!(labels, ["CRLF", "LF", "CR"]);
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

    /// VIEW-NPC-1 (ScintillaEditView.cpp:208-329, :3395-3473): with Notepad++'s defaults (NPC off,
    /// CcUniEol on) NBSP is its glyph and SOH, NEL and LS their names; NPC on names NBSP and ZWSP;
    /// CcUniEol off hides the controls; tab, line feed and letters are glyphs either way.
    #[test]
    fn characters_are_drawn_as_notepad_plus_plus_represents_them() {
        assert_eq!(drawn('\u{A0}', false, true), Drawn::Glyph);
        assert_eq!(drawn('\u{1}', false, true), Drawn::Label("SOH"));
        assert_eq!(drawn('\u{85}', false, true), Drawn::Label("NEL"));
        assert_eq!(drawn('\u{2028}', false, true), Drawn::Label("LS"));
        assert_eq!(drawn('\u{7F}', false, true), Drawn::Label("DEL"));
        assert_eq!(drawn('\u{9F}', false, true), Drawn::Label("APC"));
        assert_eq!(drawn('\u{A0}', true, true), Drawn::Label("NBSP"));
        assert_eq!(drawn('\u{200B}', true, false), Drawn::Label("ZWSP"));
        assert_eq!(drawn('\u{2004}', true, false), Drawn::Label("3/MSP"));
        assert_eq!(drawn('\u{1}', true, false), Drawn::Hidden);
        assert_eq!(drawn('\u{2029}', false, false), Drawn::Hidden);
        for c in ['\t', '\n', '\r', 'a', ' ', 'é', '\u{2800}'] {
            assert_eq!(drawn(c, true, true), Drawn::Glyph, "{c:?}");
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
}
