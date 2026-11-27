//! Notepad++'s dark-mode chrome colours (`NppDarkMode.cpp:214-345`): `config.xml`'s
//! `DarkMode colorTone` picks one of seven tones or, at 32, the twelve `customColor*` fields
//! (`Parameters.cpp:7056-7069`). Notepad++ paints its own window chrome with them while dark
//! mode is on; the app gives the ones for chrome it draws to its dark Zed theme
//! (docs/spec/02-formats/config.md, CFG-APPLY-1).

use crate::formats::config::Config;

/// `NppDarkMode::Colors` (`NppDarkMode.h:28-42`), each as RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    /// `customColorMain`.
    pub background: [u8; 3],
    /// `customColorActive`.
    pub softer_background: [u8; 3],
    /// `customColorMenuHotTrack`.
    pub hot_background: [u8; 3],
    /// `customColorTop`.
    pub pure_background: [u8; 3],
    /// `customColorError`.
    pub error_background: [u8; 3],
    /// `customColorText`.
    pub text: [u8; 3],
    /// `customColorDarkText`.
    pub darker_text: [u8; 3],
    /// `customColorDisabledText`.
    pub disabled_text: [u8; 3],
    /// `customColorLinkText`.
    pub link_text: [u8; 3],
    /// `customColorEdge`.
    pub edge: [u8; 3],
    /// `customColorHotEdge`.
    pub hot_edge: [u8; 3],
    /// `customColorDisabledEdge`.
    pub disabled_edge: [u8; 3],
}

/// The black tone, Notepad++'s default (`darkColors`, `NppDarkMode.cpp:214-228`).
pub const BLACK: Colors = Colors {
    background: [0x20, 0x20, 0x20],
    softer_background: [0x38, 0x38, 0x38],
    hot_background: [0x45, 0x45, 0x45],
    pure_background: [0x20, 0x20, 0x20],
    error_background: [0xB0, 0x00, 0x00],
    text: [0xE0, 0xE0, 0xE0],
    darker_text: [0xC0, 0xC0, 0xC0],
    disabled_text: [0x80, 0x80, 0x80],
    link_text: [0xFF, 0xFF, 0x00],
    edge: [0x64, 0x64, 0x64],
    hot_edge: [0x9B, 0x9B, 0x9B],
    disabled_edge: [0x48, 0x48, 0x48],
};

/// The colours `config`'s `DarkMode` gives (`NppDarkMode::configuredOptions`,
/// `NppDarkMode.cpp:407-418`, and `getTheme`, `:374-401`).
pub fn colors(config: &Config) -> Colors {
    let field = |attr| config.value("DarkMode", Some(attr)).unwrap_or_default();
    // `ColorTone` (`NppDarkMode.h:66-75`) and each tone's offset (`NppDarkMode.cpp:230-332`).
    let offset = match field("colorTone") {
        "1" => [0x10, 0, 0],
        "2" => [0, 0x10, 0],
        "3" => [0, 0, 0x20],
        "4" => [0x10, 0, 0x20],
        "5" => [0, 0x10, 0x20],
        "6" => [0x10, 0x10, 0],
        "32" => return custom(&field),
        _ => return BLACK,
    };
    let shift = |rgb: [u8; 3], extra: u8| {
        std::array::from_fn(|i| rgb[i].saturating_add(offset[i]).saturating_add(extra))
    };
    // `offsetEdge`, added to the edge only.
    const OFFSET_EDGE: u8 = 0x1C;
    Colors {
        background: shift(BLACK.background, 0),
        softer_background: shift(BLACK.softer_background, 0),
        hot_background: shift(BLACK.hot_background, 0),
        pure_background: shift(BLACK.pure_background, 0),
        edge: shift(BLACK.edge, OFFSET_EDGE),
        hot_edge: shift(BLACK.hot_edge, 0),
        disabled_edge: shift(BLACK.disabled_edge, 0),
        ..BLACK
    }
}

/// `darkCustomizedColors` from the `customColor*` `COLORREF`s (`0x00BBGGRR`); the reader keeps
/// the defaults for absent ones (`Parameters.cpp:7056-7069`).
fn custom<'a>(field: &impl Fn(&'static str) -> &'a str) -> Colors {
    let colour = |attr, fallback: [u8; 3]| {
        field(attr).parse::<u32>().map_or(fallback, |c| {
            let [r, g, b, _] = c.to_le_bytes();
            [r, g, b]
        })
    };
    Colors {
        background: colour("customColorMain", BLACK.background),
        softer_background: colour("customColorActive", BLACK.softer_background),
        hot_background: colour("customColorMenuHotTrack", BLACK.hot_background),
        pure_background: colour("customColorTop", BLACK.pure_background),
        error_background: colour("customColorError", BLACK.error_background),
        text: colour("customColorText", BLACK.text),
        darker_text: colour("customColorDarkText", BLACK.darker_text),
        disabled_text: colour("customColorDisabledText", BLACK.disabled_text),
        link_text: colour("customColorLinkText", BLACK.link_text),
        edge: colour("customColorEdge", BLACK.edge),
        hot_edge: colour("customColorHotEdge", BLACK.hot_edge),
        disabled_edge: colour("customColorDisabledEdge", BLACK.disabled_edge),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(fields: &[(&str, &str)]) -> Colors {
        let mut config = Config::default();
        for (attr, raw) in fields {
            assert!(config.set("DarkMode", Some(attr), raw), "{attr}");
        }
        colors(&config)
    }

    /// Each tone adds its offset to the backgrounds and edges, and `offsetEdge` to the edge
    /// (`NppDarkMode.cpp:230-332`); the error background and the texts stay black's.
    #[test]
    fn each_tone_shifts_the_backgrounds_and_edges() {
        assert_eq!(with(&[]), BLACK);
        let red = with(&[("colorTone", "1")]);
        assert_eq!(red.background, [0x30, 0x20, 0x20]);
        assert_eq!(red.softer_background, [0x48, 0x38, 0x38]);
        assert_eq!(red.hot_background, [0x55, 0x45, 0x45]);
        assert_eq!(red.pure_background, [0x30, 0x20, 0x20]);
        assert_eq!(red.edge, [0x90, 0x80, 0x80]);
        assert_eq!(red.hot_edge, [0xAB, 0x9B, 0x9B]);
        assert_eq!(red.disabled_edge, [0x58, 0x48, 0x48]);
        assert_eq!(
            (red.error_background, red.text, red.darker_text),
            (BLACK.error_background, BLACK.text, BLACK.darker_text)
        );
        assert_eq!(
            (red.disabled_text, red.link_text),
            (BLACK.disabled_text, BLACK.link_text)
        );
        for (tone, offset) in [
            ("2", [0, 0x10, 0]),
            ("3", [0, 0, 0x20]),
            ("4", [0x10, 0, 0x20]),
            ("5", [0, 0x10, 0x20]),
            ("6", [0x10, 0x10, 0]),
        ] {
            let shifted = with(&[("colorTone", tone)]);
            let expected: Vec<u8> = (0..3).map(|i| 0x20 + offset[i]).collect();
            assert_eq!(shifted.background.to_vec(), expected, "tone {tone}");
            let edge: Vec<u8> = (0..3).map(|i| 0x64 + 0x1C + offset[i]).collect();
            assert_eq!(shifted.edge.to_vec(), edge, "tone {tone}");
        }
    }

    /// Tone 32 is the `customColor*` fields, `COLORREF`s (`0x00BBGGRR`, `Parameters.cpp:7056-7069`);
    /// absent, they are black's.
    #[test]
    fn the_customized_tone_reads_the_custom_colours() {
        assert_eq!(with(&[("colorTone", "32")]), BLACK);
        let custom = with(&[
            ("colorTone", "32"),
            ("customColorTop", &0x0011_2233u32.to_string()),
            ("customColorMain", &0x0000_00FFu32.to_string()),
            ("customColorActive", "65280"),
            ("customColorText", &0x00FF_0000u32.to_string()),
            ("customColorLinkText", "65535"),
        ]);
        assert_eq!(custom.pure_background, [0x33, 0x22, 0x11]);
        assert_eq!(custom.background, [0xFF, 0, 0]);
        assert_eq!(custom.softer_background, [0, 0xFF, 0]);
        assert_eq!(custom.text, [0, 0, 0xFF]);
        assert_eq!(custom.link_text, [0xFF, 0xFF, 0]);
        assert_eq!(custom.edge, BLACK.edge);
        // The custom colours count only with tone 32.
        let toned = with(&[("colorTone", "0"), ("customColorMain", "255")]);
        assert_eq!(toned, BLACK);
    }
}
