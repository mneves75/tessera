//! Notepad++'s quotes and ghost typing (`-qn=`, `-qt=`, `-qf=`, `-qSpeed`; `winmain.cpp:296-337,
//! 745-746`; `Notepad_plus_Window.cpp:361-416`; `Notepad_plus.cpp:8033-8667`): a new document
//! typed in a character at a time, the way `threadTextPlayer` and `threadTextTroller` type it.
//! Docs: docs/spec/11-cli-and-launch.md (CLI-APP-1, Quotes).

use crate::formats::langs::LangType;

mod table;

/// How fast a quote is typed (`QuoteParams::Speed`, `Notepad_plus.h:136`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Slow,
    Rapid,
    SpeedOfLight,
}

impl Speed {
    /// `-qSpeed<n>` (`getGhostTypingSpeedFromParam`, `winmain.cpp:325-337`): 1 slow, 2 rapid,
    /// 3 speed of light; any other number none. `std::stoi` reads the leading number (and throws on
    /// none, which Tessera takes as none).
    pub fn from_param(value: &str) -> Option<Speed> {
        let digits = value
            .strip_prefix(['+', '-'])
            .map_or(value, |rest| rest)
            .trim_start_matches(|c: char| c.is_ascii_digit());
        let number = &value[..value.len() - digits.len()];
        match number.parse::<i64>().ok()? {
            1 => Some(Speed::Slow),
            2 => Some(Speed::Rapid),
            3 => Some(Speed::SpeedOfLight),
            _ => None,
        }
    }

    /// `threadTextPlayer`'s `x` and `y` (`Notepad_plus.cpp:8381-8396`): a wait is `/ x * y`.
    fn factors(self) -> (u32, u32) {
        match self {
            Speed::Slow => (1, 1),
            Speed::Rapid => (2, 1),
            Speed::SpeedOfLight => (1, 0),
        }
    }
}

/// One row of Notepad++'s quotes table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quote {
    pub quoter: &'static str,
    pub speed: Speed,
    /// `_shouldBeTrolling`: a word may be typed and taken back on the way.
    pub trolling: bool,
    pub lang: LangType,
    pub text: &'static str,
}

/// Notepad++'s quotes, in its table's order (`quotes[]`, `Notepad_plus.cpp:8033-8316`).
pub fn table() -> &'static [Quote] {
    table::QUOTES
}

/// What the command line asks to type (`getEasterEggNameFromParam`, `winmain.cpp:296-323`): the
/// first `-qn=`, else the first `-qt=`, else the first `-qf=`, enclosing quotes stripped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// `-qn=`: a quote of the table by its quoter, `random`, or `Get them all!!!`.
    Name(String),
    /// `-qt=`: the text to type.
    Text(String),
    /// `-qf=`: a file whose UTF-8 text to type, as given (made absolute when read).
    File(String),
}

impl Source {
    /// The source among the three flags' first values, `-qn=` over `-qt=` over `-qf=`.
    pub fn from_params(name: Option<&str>, text: Option<&str>, file: Option<&str>) -> Option<Self> {
        let (make, value): (fn(String) -> Source, &str) = match (name, text, file) {
            (Some(value), _, _) => (Source::Name, value),
            (None, Some(value), _) => (Source::Text, value),
            (None, None, Some(value)) => (Source::File, value),
            (None, None, None) => return None,
        };
        // winmain.cpp:316-319: both ends a quote; a lone `"` is both, and leaves nothing.
        let value = match value.strip_prefix('"') {
            Some(rest) if value.ends_with('"') => rest.strip_suffix('"').unwrap_or(rest),
            _ => value,
        };
        Some(make(value.to_owned()))
    }
}

/// The quote `-qn=<name>` names (`getQuoteIndexFrom`, `Notepad_plus.cpp:8635-8655`): its quoter
/// ignoring case, or one at random for `random`; none for `Get them all!!!` (index -2, which
/// `showQuoteFromIndex` shows nothing for) or a name no row has.
pub fn named(name: &str, random: &mut impl FnMut() -> u32) -> Option<&'static Quote> {
    let name = name.to_lowercase();
    if name == "get them all!!!" {
        return None;
    }
    if name == "random" {
        return table().get(random() as usize % table().len());
    }
    table()
        .iter()
        .find(|quote| quote.quoter.to_lowercase() == name)
}

/// The quoter of every `-qt=` and `-qf=` text (`Notepad_plus_Window.cpp:374, 399`), which, as any
/// "Anonymous" one, is not typed after the text.
pub const USER_QUOTER: &str = "Anonymous #999";

/// One thing the typing does to its document, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// `Sleep`, in milliseconds.
    Wait(u32),
    /// `SCI_APPENDTEXT` at the end, then the caret to the end (`SCI_GOTOPOS(SCI_GETLENGTH)`).
    Type(String),
    /// `SCI_DELETEBACK`: the selection, or the character before the caret.
    DeleteBack,
    /// `deleteForward` (`Notepad_plus.cpp:8601-8610`): the character after the caret.
    DeleteForward,
    /// The caret this many characters before the end (`SCI_GOTOPOS`, `:8556`).
    CaretBack(usize),
    /// The selection the characters this many before the caret (`SCI_SETSELECTION`, `:8576`).
    SelectBack(usize),
    /// The selection one character longer at its start (`selectBack`, `:8613-8626`).
    ExtendBack,
}

/// `intervalTimeArray`, `pauseTimeArray`, `actionArray` and `maxRange` (`Notepad_plus.cpp:8320-8338`).
const INTERVAL: [u32; 5] = [30, 30, 30, 30, 200];
const PAUSE: [u32; 3] = [200, 400, 600];
const TROLL_AT: u32 = 20;
const ACTIONS: u32 = 30;
const MAX_RANGE: u32 = 200;
/// `wtf[]` (`Notepad_plus.cpp:8320-8328`).
const WTF: [&str; 5] = [
    "WTF?!",
    "lol",
    "ROFL",
    "OMFG",
    "Husband is not an ATM machine!!!",
];

/// The steps that type `text` and then, unless it is an "Anonymous" one, "\n- " and `quoter`
/// (`threadTextPlayer`, `Notepad_plus.cpp:8360-8483`). `random` is C's `rand()`, `0..32768`;
/// a trolling quote may type one of `wtf[]` after a space past its 21st character and take it
/// back (`threadTextTroller`, `:8486-8592`), while the typing waits for it.
pub fn script(
    text: &str,
    quoter: &str,
    speed: Speed,
    trolling: bool,
    random: &mut impl FnMut() -> u32,
) -> Vec<Step> {
    let (x, y) = speed.factors();
    let wait = |ms: u32| ms / x * y;
    let mut steps = Vec::new();
    let mut trolled = false;
    let mut previous = '\0';
    for (i, character) in text.chars().enumerate() {
        let number = random() % MAX_RANGE;
        // :8417-8423: at most one troll, after a space, past the 20th character.
        if trolling && i > 20 && previous == ' ' && !trolled && number % ACTIONS == TROLL_AT {
            trolled = true;
            let word = WTF[random() as usize % WTF.len()];
            let start = steps.len();
            troll(word, random, &mut steps);
            // :8441-8444: the typing sleeps beside the troll, then waits for it to finish.
            let trolled_for: u32 = steps[start..]
                .iter()
                .map(|step| match step {
                    Step::Wait(ms) => *ms,
                    _ => 0,
                })
                .sum();
            let sleep = wait(1000);
            if sleep > trolled_for {
                steps.push(Step::Wait(sleep - trolled_for));
            }
        }
        let pause = if character == ' ' || character == '.' {
            PAUSE[(number % 3) as usize]
        } else {
            INTERVAL[(number % 5) as usize]
        };
        steps.push(Step::Wait(wait(number + pause)));
        steps.push(Step::Type(character.to_string()));
        previous = character;
    }
    // :8465-8481: a quoter without "Anonymous" is typed after the text.
    if !quoter.contains("Anonymous") {
        steps.push(Step::Type("\n- ".into()));
        for character in quoter.chars() {
            let number = random() % MAX_RANGE;
            steps.push(Step::Wait(wait(number + INTERVAL[(number % 5) as usize])));
            steps.push(Step::Type(character.to_string()));
        }
    }
    steps
}

/// `threadTextTroller` (`Notepad_plus.cpp:8486-8592`): `word` typed at full pace, then taken back
/// one of four ways.
fn troll(word: &str, random: &mut impl FnMut() -> u32, steps: &mut Vec<Step>) {
    for character in word.chars() {
        let number = random() % MAX_RANGE;
        let pause = if character == ' ' || character == '.' {
            PAUSE[(number % 3) as usize]
        } else {
            INTERVAL[(number % 5) as usize]
        };
        steps.push(Step::Wait(number + pause));
        steps.push(Step::Type(character.to_string()));
    }
    let len = word.chars().count();
    let short = |random: &mut dyn FnMut() -> u32| random() % (MAX_RANGE - 100);
    let paused = |random: &mut dyn FnMut() -> u32| {
        let number = random() % MAX_RANGE;
        number + PAUSE[(number % 3) as usize]
    };
    match random() % 4 {
        0 => {
            for _ in 0..len {
                steps.push(Step::Wait(short(random)));
                steps.push(Step::DeleteBack);
            }
        }
        1 => {
            steps.push(Step::CaretBack(len));
            for _ in 0..len {
                steps.push(Step::Wait(short(random)));
                steps.push(Step::DeleteForward);
            }
        }
        2 => {
            for _ in 0..len {
                let number = random() % (MAX_RANGE - 100);
                steps.push(Step::Wait(number + INTERVAL[(number % 5) as usize]));
                steps.push(Step::ExtendBack);
            }
            steps.push(Step::Wait(paused(random)));
            steps.push(Step::DeleteBack);
        }
        _ => {
            steps.push(Step::SelectBack(len));
            steps.push(Step::Wait(paused(random)));
            steps.push(Step::DeleteBack);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The typed text of `steps` on an empty document, as the editor ends with it.
    fn typed(steps: &[Step]) -> String {
        let mut text: Vec<char> = Vec::new();
        let (mut start, mut caret) = (0, 0);
        for step in steps {
            match step {
                Step::Wait(_) => {}
                Step::Type(more) => {
                    text.extend(more.chars());
                    (start, caret) = (text.len(), text.len());
                }
                Step::DeleteBack if start < caret => {
                    text.drain(start..caret);
                    caret = start;
                }
                Step::DeleteBack => {
                    caret -= 1;
                    text.remove(caret);
                    start = caret;
                }
                Step::DeleteForward => {
                    text.remove(caret);
                }
                Step::CaretBack(n) => (start, caret) = (text.len() - n, text.len() - n),
                Step::SelectBack(n) => start = caret - n,
                Step::ExtendBack => start -= 1,
            }
        }
        text.into_iter().collect()
    }

    fn waits(steps: &[Step]) -> Vec<u32> {
        steps
            .iter()
            .filter_map(|step| match step {
                Step::Wait(ms) => Some(*ms),
                _ => None,
            })
            .collect()
    }

    /// `Notepad_plus.cpp:8033-8316`, read from the clone `TESSERA_NPP_ORACLE` names: every row in
    /// order, "Notepad++" read as "Tessera" and the donation link left out.
    #[test]
    fn the_table_is_notepad_plus_plus_quotes() {
        assert_eq!(table().len(), 281);
        assert!(
            table()
                .iter()
                .all(|q| !q.quoter.contains("Notepad++") && !q.text.contains("Notepad++"))
        );
        let Some(clone) = std::env::var_os("TESSERA_NPP_ORACLE") else {
            eprintln!("skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone");
            return;
        };
        let source = std::fs::read_to_string(
            std::path::Path::new(&clone).join("PowerEditor/src/Notepad_plus.cpp"),
        )
        .expect("Notepad_plus.cpp")
        .replace("\r\n", "\n");
        let start = source
            .find("static const QuoteParams quotes[] =\n{\n")
            .expect("the table")
            + 38;
        let end = start + source[start..].find("\n};").expect("its end");
        let unescape = |text: &str| {
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                out.push(match (c, c == '\\') {
                    (_, true) => match chars.next() {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some(other) => other,
                        None => '\\',
                    },
                    (c, false) => c,
                });
            }
            out.replace("\nhttps://notepad-plus-plus.org/donate/", "")
                .replace("Notepad++", "Tessera")
        };
        let rows: Vec<&str> = source[start..end].lines().collect();
        assert_eq!(rows.len(), table().len());
        for (row, quote) in rows.iter().zip(table()) {
            let fields: Vec<&str> = row.splitn(2, "\", ").collect();
            let quoter = fields[0].trim().trim_start_matches("{L\"");
            assert_eq!(quote.quoter, unescape(quoter), "{row}");
            let rest = fields[1].trim();
            let text_at = rest.find("L\"").expect("the text");
            let head: Vec<&str> = rest[..text_at].split(',').map(str::trim).collect();
            let speed = match head[0] {
                "QuoteParams::slow" => Speed::Slow,
                "QuoteParams::rapid" => Speed::Rapid,
                _ => Speed::SpeedOfLight,
            };
            assert_eq!(
                (quote.speed, quote.trolling),
                (speed, head[1] == "true"),
                "{row}"
            );
            let lang = head[3].trim_start_matches("L_").to_lowercase();
            let lang = if lang == "text" {
                "normal".to_owned()
            } else {
                lang
            };
            assert_eq!(quote.lang.lang_name(), lang, "{row}");
            let text = rest[text_at + 2..]
                .trim_end_matches(',')
                .trim_end_matches('}');
            let text = text.strip_suffix('"').expect("a closing quote");
            assert_eq!(quote.text, unescape(text), "{row}");
        }
    }

    /// `getQuoteIndexFrom` (`Notepad_plus.cpp:8635-8655`): a quoter ignoring case, `random`, and
    /// `Get them all!!!` or an unknown name showing nothing.
    #[test]
    fn a_quote_is_named_by_its_quoter() {
        let mut never = || -> u32 { unreachable!() };
        assert_eq!(
            named("linus torvalds", &mut never).map(|q| q.speed),
            Some(Speed::Slow)
        );
        assert_eq!(named("Get Them All!!!", &mut never), None);
        assert_eq!(named("nobody", &mut never), None);
        let mut three = || 3;
        assert_eq!(named("RANDOM", &mut three), Some(&table()[3]));
    }

    /// `winmain.cpp:296-337`: `-qn=` over `-qt=` over `-qf=`, enclosing quotes stripped (a lone
    /// `"` leaves nothing); `-qSpeed` 1 to 3, read as `std::stoi` reads.
    #[test]
    fn the_flags_choose_the_source_and_speed() {
        assert_eq!(
            Source::from_params(Some("\"Linus Torvalds\""), Some("t"), None),
            Some(Source::Name("Linus Torvalds".into()))
        );
        assert_eq!(
            Source::from_params(None, Some("\"a b\""), Some("f")),
            Some(Source::Text("a b".into()))
        );
        assert_eq!(
            Source::from_params(None, None, Some("q.txt")),
            Some(Source::File("q.txt".into()))
        );
        assert_eq!(
            Source::from_params(None, Some("\""), None),
            Some(Source::Text(String::new()))
        );
        assert_eq!(Source::from_params(None, None, None), None);
        assert_eq!(Speed::from_param("1"), Some(Speed::Slow));
        assert_eq!(Speed::from_param("3x"), Some(Speed::SpeedOfLight));
        assert_eq!(Speed::from_param("+2"), Some(Speed::Rapid));
        for none in ["0", "4", "-1", "", "x"] {
            assert_eq!(Speed::from_param(none), None, "{none}");
        }
    }

    /// `threadTextPlayer` (`Notepad_plus.cpp:8398-8481`): each character after a wait of
    /// `(n + interval[n % 5]) / x * y`, a space or full stop `pause[n % 3]`, then "\n- " and the
    /// quoter unless "Anonymous"; at the speed of light every wait is nought.
    #[test]
    fn typing_waits_before_each_character_then_types_the_quoter() {
        let mut numbers = [7u32, 211, 3, 9, 42].into_iter().cycle();
        let mut random = move || numbers.next().expect("a number");
        let steps = script("a. b", "Me", Speed::Rapid, false, &mut random);
        assert_eq!(typed(&steps), "a. b\n- Me");
        // a: 7 + 30; ".": 11 + 600; " ": 3 + 200; b: 9 + 200; M: 42 + 30; e: 7 + 30; halved.
        assert_eq!(waits(&steps), [18, 305, 101, 104, 36, 18]);
        let slow = script("a", "Anonymous #1", Speed::Slow, false, &mut || 7);
        assert_eq!((typed(&slow), waits(&slow)), ("a".to_owned(), vec![37]));
        let light = script("ab", "Me", Speed::SpeedOfLight, false, &mut || 7);
        assert!(waits(&light).iter().all(|ms| *ms == 0));
    }

    /// `threadTextTroller` (`Notepad_plus.cpp:8486-8592`): once at most, after a space past the
    /// 21st character, when `n % 30 == 20`, a `wtf[]` word is typed and taken back each of the
    /// four ways, and the text ends as if it never was.
    #[test]
    fn a_troll_is_typed_and_taken_back() {
        let text = "one two three four five six seven";
        for method in 0..4u32 {
            // 20 % 30 is the troll; then the word ("ROFL", 2 % 5) and its method, then 0s.
            let mut calls = 0u32;
            let mut random = move || {
                calls += 1;
                match calls {
                    25 => 20,
                    26 => 2,
                    31 => method,
                    _ => 0,
                }
            };
            let steps = script(text, "Anonymous #1", Speed::Rapid, true, &mut random);
            let words: String = steps
                .iter()
                .filter_map(|step| match step {
                    Step::Type(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            assert!(words.contains("ROFL"), "method {method}: {words}");
            assert_eq!(typed(&steps), text, "method {method}");
        }
        let mut twenty = || 20;
        let quiet = script(text, "Anonymous #1", Speed::Rapid, false, &mut twenty);
        assert_eq!(
            quiet.len(),
            2 * text.chars().count(),
            "no troll unless the quote trolls"
        );
    }
}
