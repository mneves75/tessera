//! Scintilla's Unicode case folding, which a search without Match Case compares through
//! (`CaseFolderUnicode::Fold`, scintilla/src/CaseFolder.cxx:54, in a UTF-8 document). Ported from
//! scintilla/src/CaseConvert.cxx at Notepad++ v8.9.9: its three generated tables, copied
//! mechanically (only the Original and Folded fields of `complexCaseConversions` are kept), and
//! `CaseConverter::SetupConversions(CaseConversion::fold)` (CaseConvert.cxx:715), which builds the
//! map from them. A character with no entry folds to itself.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The folded form of `c`, when it has one.
fn folded(c: char) -> Option<&'static str> {
    static FOLDS: OnceLock<HashMap<char, String>> = OnceLock::new();
    let folds = FOLDS.get_or_init(|| {
        let mut folds = HashMap::new();
        let mut add = |character: u32, converted: String| {
            if let Some(character) = char::from_u32(character) {
                folds.insert(character, converted);
            }
        };
        // `AddSymmetric(fold, lower, upper)`: the upper form folds to the lower one.
        let symmetric = |lower: u32| char::from_u32(lower).map(String::from).unwrap_or_default();
        for range in SYMMETRIC_RANGES.chunks_exact(4) {
            let (lower, upper, length, pitch) = (range[0], range[1], range[2], range[3]);
            for j in (0..length * pitch).step_by(pitch as usize) {
                add(upper + j, symmetric(lower + j));
            }
        }
        for pair in SYMMETRIC.chunks_exact(2) {
            add(pair[1], symmetric(pair[0]));
        }
        let mut fields = COMPLEX.split('|');
        while let (Some(origin), Some(fold)) = (fields.next(), fields.next()) {
            if let Some(origin) = origin.chars().next() {
                add(origin as u32, fold.to_string());
            }
        }
        folds
    });
    folds.get(&c).map(String::as_str)
}

/// Appends `c` folded to `out`.
pub(super) fn push_folded(c: char, out: &mut String) {
    match folded(c) {
        Some(fold) => out.push_str(fold),
        None => out.push(c),
    }
}

/// `text` folded character by character (`CaseConverter::CaseConvertString`).
pub(super) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_folded(c, &mut out);
    }
    out
}

/// `symmetricCaseConversionRanges`: lower, upper, range length, range pitch.
#[rustfmt::skip]
const SYMMETRIC_RANGES: &[u32] = &[
    97, 65, 26, 1,
    224, 192, 23, 1,
    248, 216, 7, 1,
    257, 256, 24, 2,
    314, 313, 8, 2,
    331, 330, 23, 2,
    462, 461, 8, 2,
    479, 478, 9, 2,
    505, 504, 20, 2,
    547, 546, 9, 2,
    583, 582, 5, 2,
    945, 913, 17, 1,
    963, 931, 9, 1,
    985, 984, 12, 2,
    1072, 1040, 32, 1,
    1104, 1024, 16, 1,
    1121, 1120, 17, 2,
    1163, 1162, 27, 2,
    1218, 1217, 7, 2,
    1233, 1232, 48, 2,
    1377, 1329, 38, 1,
    4304, 7312, 43, 1,
    7681, 7680, 75, 2,
    7841, 7840, 48, 2,
    7936, 7944, 8, 1,
    7952, 7960, 6, 1,
    7968, 7976, 8, 1,
    7984, 7992, 8, 1,
    8000, 8008, 6, 1,
    8032, 8040, 8, 1,
    8560, 8544, 16, 1,
    9424, 9398, 26, 1,
    11312, 11264, 48, 1,
    11393, 11392, 50, 2,
    11520, 4256, 38, 1,
    42561, 42560, 23, 2,
    42625, 42624, 14, 2,
    42787, 42786, 7, 2,
    42803, 42802, 31, 2,
    42879, 42878, 5, 2,
    42903, 42902, 10, 2,
    42933, 42932, 8, 2,
    42957, 42956, 8, 2,
    65345, 65313, 26, 1,
    66600, 66560, 40, 1,
    66776, 66736, 36, 1,
    66967, 66928, 11, 1,
    66979, 66940, 15, 1,
    66995, 66956, 7, 1,
    68800, 68736, 51, 1,
    68976, 68944, 22, 1,
    71872, 71840, 32, 1,
    93792, 93760, 32, 1,
    93883, 93856, 25, 1,
    125218, 125184, 34, 1,
];

/// `symmetricCaseConversions`: lower, upper.
#[rustfmt::skip]
const SYMMETRIC: &[u32] = &[
    255, 376, 307, 306, 309, 308, 311, 310,
    378, 377, 380, 379, 382, 381, 384, 579,
    387, 386, 389, 388, 392, 391, 396, 395,
    402, 401, 405, 502, 409, 408, 410, 573,
    411, 42972, 414, 544, 417, 416, 419, 418,
    421, 420, 424, 423, 429, 428, 432, 431,
    436, 435, 438, 437, 441, 440, 445, 444,
    447, 503, 454, 452, 457, 455, 460, 458,
    477, 398, 499, 497, 501, 500, 572, 571,
    575, 11390, 576, 11391, 578, 577, 592, 11375,
    593, 11373, 594, 11376, 595, 385, 596, 390,
    598, 393, 599, 394, 601, 399, 603, 400,
    604, 42923, 608, 403, 609, 42924, 611, 404,
    612, 42955, 613, 42893, 614, 42922, 616, 407,
    617, 406, 618, 42926, 619, 11362, 620, 42925,
    623, 412, 625, 11374, 626, 413, 629, 415,
    637, 11364, 640, 422, 642, 42949, 643, 425,
    647, 42929, 648, 430, 649, 580, 650, 433,
    651, 434, 652, 581, 658, 439, 669, 42930,
    670, 42928, 881, 880, 883, 882, 887, 886,
    891, 1021, 892, 1022, 893, 1023, 940, 902,
    941, 904, 942, 905, 943, 906, 972, 908,
    973, 910, 974, 911, 983, 975, 1010, 1017,
    1011, 895, 1016, 1015, 1019, 1018, 1231, 1216,
    4349, 7357, 4350, 7358, 4351, 7359, 7306, 7305,
    7545, 42877, 7549, 11363, 7566, 42950, 8017, 8025,
    8019, 8027, 8021, 8029, 8023, 8031, 8048, 8122,
    8049, 8123, 8050, 8136, 8051, 8137, 8052, 8138,
    8053, 8139, 8054, 8154, 8055, 8155, 8056, 8184,
    8057, 8185, 8058, 8170, 8059, 8171, 8060, 8186,
    8061, 8187, 8112, 8120, 8113, 8121, 8144, 8152,
    8145, 8153, 8160, 8168, 8161, 8169, 8165, 8172,
    8526, 8498, 8580, 8579, 11361, 11360, 11365, 570,
    11366, 574, 11368, 11367, 11370, 11369, 11372, 11371,
    11379, 11378, 11382, 11381, 11500, 11499, 11502, 11501,
    11507, 11506, 11559, 4295, 11565, 4301, 42874, 42873,
    42876, 42875, 42892, 42891, 42897, 42896, 42899, 42898,
    42900, 42948, 42952, 42951, 42954, 42953, 42998, 42997,
    43859, 42931, 67003, 66964, 67004, 66965,
];

/// `complexCaseConversions`, the Original and Folded fields of the rows with a fold.
#[rustfmt::skip]
const COMPLEX: &str = "\
    \u{b5}|\u{3bc}|\
    \u{df}|ss|\
    \u{130}|i\u{307}|\
    \u{149}|\u{2bc}n|\
    \u{17f}|s|\
    \u{1c5}|\u{1c6}|\
    \u{1c8}|\u{1c9}|\
    \u{1cb}|\u{1cc}|\
    \u{1f0}|j\u{30c}|\
    \u{1f2}|\u{1f3}|\
    \u{345}|\u{3b9}|\
    \u{390}|\u{3b9}\u{308}\u{301}|\
    \u{3b0}|\u{3c5}\u{308}\u{301}|\
    \u{3c2}|\u{3c3}|\
    \u{3d0}|\u{3b2}|\
    \u{3d1}|\u{3b8}|\
    \u{3d5}|\u{3c6}|\
    \u{3d6}|\u{3c0}|\
    \u{3f0}|\u{3ba}|\
    \u{3f1}|\u{3c1}|\
    \u{3f4}|\u{3b8}|\
    \u{3f5}|\u{3b5}|\
    \u{587}|\u{565}\u{582}|\
    \u{13f8}|\u{13f0}|\
    \u{13f9}|\u{13f1}|\
    \u{13fa}|\u{13f2}|\
    \u{13fb}|\u{13f3}|\
    \u{13fc}|\u{13f4}|\
    \u{13fd}|\u{13f5}|\
    \u{1c80}|\u{432}|\
    \u{1c81}|\u{434}|\
    \u{1c82}|\u{43e}|\
    \u{1c83}|\u{441}|\
    \u{1c84}|\u{442}|\
    \u{1c85}|\u{442}|\
    \u{1c86}|\u{44a}|\
    \u{1c87}|\u{463}|\
    \u{1c88}|\u{a64b}|\
    \u{1e96}|h\u{331}|\
    \u{1e97}|t\u{308}|\
    \u{1e98}|w\u{30a}|\
    \u{1e99}|y\u{30a}|\
    \u{1e9a}|a\u{2be}|\
    \u{1e9b}|\u{1e61}|\
    \u{1e9e}|ss|\
    \u{1f50}|\u{3c5}\u{313}|\
    \u{1f52}|\u{3c5}\u{313}\u{300}|\
    \u{1f54}|\u{3c5}\u{313}\u{301}|\
    \u{1f56}|\u{3c5}\u{313}\u{342}|\
    \u{1f80}|\u{1f00}\u{3b9}|\
    \u{1f81}|\u{1f01}\u{3b9}|\
    \u{1f82}|\u{1f02}\u{3b9}|\
    \u{1f83}|\u{1f03}\u{3b9}|\
    \u{1f84}|\u{1f04}\u{3b9}|\
    \u{1f85}|\u{1f05}\u{3b9}|\
    \u{1f86}|\u{1f06}\u{3b9}|\
    \u{1f87}|\u{1f07}\u{3b9}|\
    \u{1f88}|\u{1f00}\u{3b9}|\
    \u{1f89}|\u{1f01}\u{3b9}|\
    \u{1f8a}|\u{1f02}\u{3b9}|\
    \u{1f8b}|\u{1f03}\u{3b9}|\
    \u{1f8c}|\u{1f04}\u{3b9}|\
    \u{1f8d}|\u{1f05}\u{3b9}|\
    \u{1f8e}|\u{1f06}\u{3b9}|\
    \u{1f8f}|\u{1f07}\u{3b9}|\
    \u{1f90}|\u{1f20}\u{3b9}|\
    \u{1f91}|\u{1f21}\u{3b9}|\
    \u{1f92}|\u{1f22}\u{3b9}|\
    \u{1f93}|\u{1f23}\u{3b9}|\
    \u{1f94}|\u{1f24}\u{3b9}|\
    \u{1f95}|\u{1f25}\u{3b9}|\
    \u{1f96}|\u{1f26}\u{3b9}|\
    \u{1f97}|\u{1f27}\u{3b9}|\
    \u{1f98}|\u{1f20}\u{3b9}|\
    \u{1f99}|\u{1f21}\u{3b9}|\
    \u{1f9a}|\u{1f22}\u{3b9}|\
    \u{1f9b}|\u{1f23}\u{3b9}|\
    \u{1f9c}|\u{1f24}\u{3b9}|\
    \u{1f9d}|\u{1f25}\u{3b9}|\
    \u{1f9e}|\u{1f26}\u{3b9}|\
    \u{1f9f}|\u{1f27}\u{3b9}|\
    \u{1fa0}|\u{1f60}\u{3b9}|\
    \u{1fa1}|\u{1f61}\u{3b9}|\
    \u{1fa2}|\u{1f62}\u{3b9}|\
    \u{1fa3}|\u{1f63}\u{3b9}|\
    \u{1fa4}|\u{1f64}\u{3b9}|\
    \u{1fa5}|\u{1f65}\u{3b9}|\
    \u{1fa6}|\u{1f66}\u{3b9}|\
    \u{1fa7}|\u{1f67}\u{3b9}|\
    \u{1fa8}|\u{1f60}\u{3b9}|\
    \u{1fa9}|\u{1f61}\u{3b9}|\
    \u{1faa}|\u{1f62}\u{3b9}|\
    \u{1fab}|\u{1f63}\u{3b9}|\
    \u{1fac}|\u{1f64}\u{3b9}|\
    \u{1fad}|\u{1f65}\u{3b9}|\
    \u{1fae}|\u{1f66}\u{3b9}|\
    \u{1faf}|\u{1f67}\u{3b9}|\
    \u{1fb2}|\u{1f70}\u{3b9}|\
    \u{1fb3}|\u{3b1}\u{3b9}|\
    \u{1fb4}|\u{3ac}\u{3b9}|\
    \u{1fb6}|\u{3b1}\u{342}|\
    \u{1fb7}|\u{3b1}\u{342}\u{3b9}|\
    \u{1fbc}|\u{3b1}\u{3b9}|\
    \u{1fbe}|\u{3b9}|\
    \u{1fc2}|\u{1f74}\u{3b9}|\
    \u{1fc3}|\u{3b7}\u{3b9}|\
    \u{1fc4}|\u{3ae}\u{3b9}|\
    \u{1fc6}|\u{3b7}\u{342}|\
    \u{1fc7}|\u{3b7}\u{342}\u{3b9}|\
    \u{1fcc}|\u{3b7}\u{3b9}|\
    \u{1fd2}|\u{3b9}\u{308}\u{300}|\
    \u{1fd3}|\u{3b9}\u{308}\u{301}|\
    \u{1fd6}|\u{3b9}\u{342}|\
    \u{1fd7}|\u{3b9}\u{308}\u{342}|\
    \u{1fe2}|\u{3c5}\u{308}\u{300}|\
    \u{1fe3}|\u{3c5}\u{308}\u{301}|\
    \u{1fe4}|\u{3c1}\u{313}|\
    \u{1fe6}|\u{3c5}\u{342}|\
    \u{1fe7}|\u{3c5}\u{308}\u{342}|\
    \u{1ff2}|\u{1f7c}\u{3b9}|\
    \u{1ff3}|\u{3c9}\u{3b9}|\
    \u{1ff4}|\u{3ce}\u{3b9}|\
    \u{1ff6}|\u{3c9}\u{342}|\
    \u{1ff7}|\u{3c9}\u{342}\u{3b9}|\
    \u{1ffc}|\u{3c9}\u{3b9}|\
    \u{2126}|\u{3c9}|\
    \u{212a}|k|\
    \u{212b}|\u{e5}|\
    \u{ab70}|\u{13a0}|\
    \u{ab71}|\u{13a1}|\
    \u{ab72}|\u{13a2}|\
    \u{ab73}|\u{13a3}|\
    \u{ab74}|\u{13a4}|\
    \u{ab75}|\u{13a5}|\
    \u{ab76}|\u{13a6}|\
    \u{ab77}|\u{13a7}|\
    \u{ab78}|\u{13a8}|\
    \u{ab79}|\u{13a9}|\
    \u{ab7a}|\u{13aa}|\
    \u{ab7b}|\u{13ab}|\
    \u{ab7c}|\u{13ac}|\
    \u{ab7d}|\u{13ad}|\
    \u{ab7e}|\u{13ae}|\
    \u{ab7f}|\u{13af}|\
    \u{ab80}|\u{13b0}|\
    \u{ab81}|\u{13b1}|\
    \u{ab82}|\u{13b2}|\
    \u{ab83}|\u{13b3}|\
    \u{ab84}|\u{13b4}|\
    \u{ab85}|\u{13b5}|\
    \u{ab86}|\u{13b6}|\
    \u{ab87}|\u{13b7}|\
    \u{ab88}|\u{13b8}|\
    \u{ab89}|\u{13b9}|\
    \u{ab8a}|\u{13ba}|\
    \u{ab8b}|\u{13bb}|\
    \u{ab8c}|\u{13bc}|\
    \u{ab8d}|\u{13bd}|\
    \u{ab8e}|\u{13be}|\
    \u{ab8f}|\u{13bf}|\
    \u{ab90}|\u{13c0}|\
    \u{ab91}|\u{13c1}|\
    \u{ab92}|\u{13c2}|\
    \u{ab93}|\u{13c3}|\
    \u{ab94}|\u{13c4}|\
    \u{ab95}|\u{13c5}|\
    \u{ab96}|\u{13c6}|\
    \u{ab97}|\u{13c7}|\
    \u{ab98}|\u{13c8}|\
    \u{ab99}|\u{13c9}|\
    \u{ab9a}|\u{13ca}|\
    \u{ab9b}|\u{13cb}|\
    \u{ab9c}|\u{13cc}|\
    \u{ab9d}|\u{13cd}|\
    \u{ab9e}|\u{13ce}|\
    \u{ab9f}|\u{13cf}|\
    \u{aba0}|\u{13d0}|\
    \u{aba1}|\u{13d1}|\
    \u{aba2}|\u{13d2}|\
    \u{aba3}|\u{13d3}|\
    \u{aba4}|\u{13d4}|\
    \u{aba5}|\u{13d5}|\
    \u{aba6}|\u{13d6}|\
    \u{aba7}|\u{13d7}|\
    \u{aba8}|\u{13d8}|\
    \u{aba9}|\u{13d9}|\
    \u{abaa}|\u{13da}|\
    \u{abab}|\u{13db}|\
    \u{abac}|\u{13dc}|\
    \u{abad}|\u{13dd}|\
    \u{abae}|\u{13de}|\
    \u{abaf}|\u{13df}|\
    \u{abb0}|\u{13e0}|\
    \u{abb1}|\u{13e1}|\
    \u{abb2}|\u{13e2}|\
    \u{abb3}|\u{13e3}|\
    \u{abb4}|\u{13e4}|\
    \u{abb5}|\u{13e5}|\
    \u{abb6}|\u{13e6}|\
    \u{abb7}|\u{13e7}|\
    \u{abb8}|\u{13e8}|\
    \u{abb9}|\u{13e9}|\
    \u{abba}|\u{13ea}|\
    \u{abbb}|\u{13eb}|\
    \u{abbc}|\u{13ec}|\
    \u{abbd}|\u{13ed}|\
    \u{abbe}|\u{13ee}|\
    \u{abbf}|\u{13ef}|\
    \u{fb00}|ff|\
    \u{fb01}|fi|\
    \u{fb02}|fl|\
    \u{fb03}|ffi|\
    \u{fb04}|ffl|\
    \u{fb05}|st|\
    \u{fb06}|st|\
    \u{fb13}|\u{574}\u{576}|\
    \u{fb14}|\u{574}\u{565}|\
    \u{fb15}|\u{574}\u{56b}|\
    \u{fb16}|\u{57e}\u{576}|\
    \u{fb17}|\u{574}\u{56d}|\
";

#[cfg(test)]
mod tests {
    /// Rows from each table: a symmetric range (A-Z), a singleton (the Kelvin sign), complex rows
    /// (ß, ẞ, İ, the ﬀ ligature, Cherokee small letters folding to the capitals) and characters
    /// without a fold.
    #[test]
    fn folds_as_scintilla_does() {
        for (text, folded) in [
            ("AbC", "abc"),
            ("\u{212a}", "k"),
            ("Straße", "strasse"),
            ("\u{1e9e}", "ss"),
            ("\u{130}", "i\u{307}"),
            ("\u{fb00}", "ff"),
            ("\u{ab70}\u{13a0}", "\u{13a0}\u{13a0}"),
            ("1 + 1", "1 + 1"),
        ] {
            assert_eq!(super::fold(text), folded, "{text}");
        }
    }
}
