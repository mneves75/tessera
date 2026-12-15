//! The Character Panel (07-panels, CHAR-*): Notepad++'s 256 rows for a document's code page.
//! Source: `src/WinControls/AnsiCharPanel/` (`asciiListView.cpp`, `ansiCharPanel.cpp`) at v8.9.9.

use crate::codepage::CodePage;

/// The code page Windows' `CP_ACP` (0) stands for: Tessera's `defaultCodepage()`, 1252
/// (ENC-SYS-1).
const ACP: u32 = 1252;

/// The list's columns, in Notepad++'s order (`ansiCharPanel.cpp:55-67`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Value,
    Hex,
    Character,
    HtmlName,
    HtmlDecimal,
    HtmlHex,
}

pub const COLUMNS: [Column; 6] = [
    Column::Value,
    Column::Hex,
    Column::Character,
    Column::HtmlName,
    Column::HtmlDecimal,
    Column::HtmlHex,
];

impl Column {
    pub fn title(self) -> &'static str {
        match self {
            Column::Value => "Value",
            Column::Hex => "Hex",
            Column::Character => "Character",
            Column::HtmlName => "HTML Name",
            Column::HtmlDecimal => "HTML Decimal",
            Column::HtmlHex => "HTML Hexadecimal",
        }
    }
}

/// One byte's row (`setValues`, asciiListView.cpp:516-575).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub byte: u8,
    value: String,
    hex: String,
    character: String,
    html_name: &'static str,
    html_decimal: String,
    html_hex: String,
}

impl Row {
    pub fn cell(&self, column: Column) -> &str {
        match column {
            Column::Value => &self.value,
            Column::Hex => &self.hex,
            Column::Character => &self.character,
            Column::HtmlName => self.html_name,
            Column::HtmlDecimal => &self.html_decimal,
            Column::HtmlHex => &self.html_hex,
        }
    }
}

/// The 256 rows for `code_page`, the document's character set, `None` for a document without one
/// (`getEncoding() == -1`, read as `CP_ACP`; `ansiCharPanel.cpp:70-71`, asciiListView.cpp:33-34).
/// The HTML columns are filled for `CP_ACP` and 1252 only.
pub fn rows(code_page: Option<u32>) -> Vec<Row> {
    let number = code_page.unwrap_or(0);
    let page = page(code_page);
    let html = number == 0 || number == ACP;
    (0..=255u8)
        .map(|byte| {
            let (html_decimal, html_hex) = if !html {
                (String::new(), String::new())
            } else if ((32..=126).contains(&byte) && byte != b'-') || byte >= 160 {
                (format!("&#{byte};"), format!("&#x{byte:x};"))
            } else if let Some(&(_, n)) = HTML_NUMBERS.iter().find(|(b, _)| *b == byte) {
                (format!("&#{n};"), format!("&#x{n:x};"))
            } else {
                (String::new(), String::new())
            };
            Row {
                byte,
                value: byte.to_string(),
                hex: format!("{byte:02X}"),
                character: label(page, byte),
                html_name: if html { HTML_NAMES[byte as usize] } else { "" },
                html_decimal,
                html_hex,
            }
        })
        .collect()
}

/// What a double click on `column` of `row` inserts (`ansiCharPanel.cpp:94-117`): the Character
/// column inserts the byte's character in the document's code page, `CP_ACP` without one
/// (`insertChar`, :163-194; a UTF-8 or ANSI document shows that same character); any other
/// column inserts its text (`insertString`, :196-221). Enter inserts the character (:120-131).
pub fn insertion(row: &Row, column: Column, code_page: Option<u32>) -> String {
    match column {
        Column::Character => page(code_page).decode(&[row.byte]),
        other => row.cell(other).to_owned(),
    }
}

fn page(code_page: Option<u32>) -> CodePage {
    let number = code_page.filter(|&n| n != 0).unwrap_or(ACP);
    CodePage::new(number)
        .or_else(|_| CodePage::new(ACP))
        .expect("1252 has a table")
}

/// The Character column (`getAscii`, asciiListView.cpp:43-126): control names for 0-32 and 127,
/// otherwise the byte decoded in the code page.
fn label(page: CodePage, byte: u8) -> String {
    const CONTROLS: [&str; 33] = [
        "NULL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "TAB", "LF", "VT", "FF",
        "CR", "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM",
        "SUB", "ESC", "FS", "GS", "RS", "US", "Space",
    ];
    match byte {
        0..=32 => CONTROLS[byte as usize].to_owned(),
        127 => "DEL".to_owned(),
        _ => page.decode(&[byte]),
    }
}

/// `getHtmlName` (asciiListView.cpp:128-447), by byte; empty where Notepad++ has no name.
#[rustfmt::skip]
const HTML_NAMES: [&str; 256] = [
    "", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "&excl;", "&quot;", "&num;", "&dollar;", "&percnt;", "&amp;", "&apos;",
    "&lpar;", "&rpar;", "&ast;", "&plus;", "&comma;", "&minus;", "&period;", "&sol;",
    "", "", "", "", "", "", "", "",
    "", "", "&colon;", "&semi;", "&lt;", "&equals;", "&gt;", "&quest;",
    "&commat;", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "", "", "&lbrack;", "&bsol;", "&rbrack;", "&Hat;", "&lowbar;",
    "&grave;", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "",
    "", "", "", "&lbrace;", "&vert;", "&rbrace;", "", "",
    "&euro;", "", "&sbquo;", "&fnof;", "&bdquo;", "&hellip;", "&dagger;", "&Dagger;",
    "&circ;", "&permil;", "&Scaron;", "&lsaquo;", "&OElig;", "", "&Zcaron;", "",
    "", "&lsquo;", "&rsquo;", "&ldquo;", "&rdquo;", "&bull;", "&ndash;", "&mdash;",
    "&tilde;", "&trade;", "&scaron;", "&rsaquo;", "&oelig;", "", "&zcaron;", "&Yuml;",
    "&nbsp;", "&iexcl;", "&cent;", "&pound;", "&curren;", "&yen;", "&brvbar;", "&sect;",
    "&uml;", "&copy;", "&ordf;", "&laquo;", "&not;", "&shy;", "&reg;", "&macr;",
    "&deg;", "&plusmn;", "&sup2;", "&sup3;", "&acute;", "&micro;", "&para;", "&middot;",
    "&cedil;", "&sup1;", "&ordm;", "&raquo;", "&frac14;", "&frac12;", "&frac34;", "&iquest;",
    "&Agrave;", "&Aacute;", "&Acirc;", "&Atilde;", "&Auml;", "&Aring;", "&AElig;", "&Ccedil;",
    "&Egrave;", "&Eacute;", "&Ecirc;", "&Euml;", "&Igrave;", "&Iacute;", "&Icirc;", "&Iuml;",
    "&ETH;", "&Ntilde;", "&Ograve;", "&Oacute;", "&Ocirc;", "&Otilde;", "&Ouml;", "&times;",
    "&Oslash;", "&Ugrave;", "&Uacute;", "&Ucirc;", "&Uuml;", "&Yacute;", "&THORN;", "&szlig;",
    "&agrave;", "&aacute;", "&acirc;", "&atilde;", "&auml;", "&aring;", "&aelig;", "&ccedil;",
    "&egrave;", "&eacute;", "&ecirc;", "&euml;", "&igrave;", "&iacute;", "&icirc;", "&iuml;",
    "&eth;", "&ntilde;", "&ograve;", "&oacute;", "&ocirc;", "&otilde;", "&ouml;", "&divide;",
    "&oslash;", "&ugrave;", "&uacute;", "&ucirc;", "&uuml;", "&yacute;", "&thorn;", "&yuml;",
];

/// `getHtmlNumber` (asciiListView.cpp:449-514): the Unicode value of the bytes outside 32-126
/// and 160-255, and of `-`, that have one.
const HTML_NUMBERS: &[(u8, u32)] = &[
    (45, 8722),
    (128, 8364),
    (130, 8218),
    (131, 402),
    (132, 8222),
    (133, 8230),
    (134, 8224),
    (135, 8225),
    (136, 710),
    (137, 8240),
    (138, 352),
    (139, 8249),
    (140, 338),
    (142, 381),
    (145, 8216),
    (146, 8217),
    (147, 8220),
    (148, 8221),
    (149, 8226),
    (150, 8211),
    (151, 8212),
    (152, 732),
    (153, 8482),
    (154, 353),
    (155, 8250),
    (156, 339),
    (158, 382),
    (159, 376),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(row: &Row) -> [String; 6] {
        COLUMNS.map(|c| row.cell(c).to_owned())
    }

    /// CHAR-ROW-1.
    #[test]
    fn rows_follow_the_code_page_and_fill_html_only_for_1252() {
        let ansi = rows(None);
        assert_eq!(ansi.len(), 256);
        assert_eq!(cells(&ansi[0]), ["0", "00", "NULL", "", "", ""]);
        assert_eq!(
            cells(&ansi[32]),
            ["32", "20", "Space", "", "&#32;", "&#x20;"]
        );
        assert_eq!(
            cells(&ansi[38]),
            ["38", "26", "&", "&amp;", "&#38;", "&#x26;"]
        );
        // `-` is numbered as U+2212, the minus sign its name stands for.
        assert_eq!(
            cells(&ansi[45]),
            ["45", "2D", "-", "&minus;", "&#8722;", "&#x2212;"]
        );
        assert_eq!(cells(&ansi[65])[3..], ["", "&#65;", "&#x41;"]);
        assert_eq!(cells(&ansi[127]), ["127", "7F", "DEL", "", "", ""]);
        assert_eq!(
            cells(&ansi[128]),
            ["128", "80", "€", "&euro;", "&#8364;", "&#x20ac;"]
        );
        assert_eq!(cells(&ansi[129])[2..], ["\u{81}", "", "", ""]);
        assert_eq!(
            cells(&ansi[233]),
            ["233", "E9", "é", "&eacute;", "&#233;", "&#xe9;"]
        );
        assert_eq!(rows(Some(1252)), ansi);

        // Another code page: its characters, no HTML.
        let greek = rows(Some(1253));
        assert_eq!(cells(&greek[0xE1]), ["225", "E1", "α", "", "", ""]);
    }

    /// CHAR-INS-1.
    #[test]
    fn the_character_column_inserts_the_character_and_others_their_text() {
        let greek = rows(Some(1253));
        assert_eq!(insertion(&greek[0xE1], Column::Character, Some(1253)), "α");
        assert_eq!(insertion(&greek[0xE1], Column::Hex, Some(1253)), "E1");
        let ansi = rows(None);
        assert_eq!(insertion(&ansi[9], Column::Character, None), "\t");
        assert_eq!(insertion(&ansi[9], Column::Value, None), "9");
        assert_eq!(insertion(&ansi[128], Column::HtmlName, None), "&euro;");
        assert_eq!(insertion(&ansi[128], Column::Character, None), "€");
    }
}
