//! Edit › Insert › Date Time (customized) (EDIT-DATE-1, docs/spec/03-editing.md):
//! `getDateTimeStrFrom` (`MISC/Common/Common.cpp:1635-1673` at v8.9.9) over config.xml's
//! `insertDateTime customizedFormat`.
//!
//! Notepad++ escapes every `t` to `\x01` (`escapeTimeFormat`, `:1591-1603`), formats the time
//! tokens with `GetTimeFormatEx`, formats the date tokens of that result with `GetDateFormatEx`,
//! then turns `\x01\x01` into the AM/PM string and a lone `\x01` into its first character
//! (`unescapeTimeFormat`, `:1606-1632`). Each Windows pass copies text in single quotes without
//! the quotes (`''` is a quote), so text quoted for the time pass is read again by the date pass.

/// A local time, as `SYSTEMTIME` holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    /// 0 is Sunday, as `wDayOfWeek`.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// The locale's names the tokens use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    /// January first.
    pub months: [String; 12],
    pub short_months: [String; 12],
    /// Sunday first.
    pub days: [String; 7],
    pub short_days: [String; 7],
    pub am: String,
    pub pm: String,
    /// `g`/`gg`, the era of the Gregorian calendar.
    pub era: String,
}

const ESCAPE: char = '\u{1}';

/// `getDateTimeStrFrom(format, moment)` in the locale of `names`.
pub fn format(format: &str, moment: &Moment, names: &Names) -> String {
    let escaped: String = format
        .chars()
        .map(|c| if c == 't' { ESCAPE } else { c })
        .collect();
    let has_midday = format.contains('t');
    let time = pass(&escaped, |c, run| time_token(c, run, moment));
    let mut result = pass(&time, |c, run| date_token(c, run, moment, names));
    if has_midday {
        let midday = if moment.hour < 12 {
            &names.am
        } else {
            &names.pm
        };
        result = unescape(&result, midday);
    }
    result
}

/// One Windows formatting pass: runs of a token letter go to `token` (None leaves them as
/// they are); quoted text is copied without its quotes, `''` giving one quote.
fn pass(format: &str, mut token: impl FnMut(char, usize) -> Option<String>) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|&&next| next == c).count();
        match token(c, run) {
            Some(text) => out.push_str(&text),
            None => out.extend(std::iter::repeat_n(c, run)),
        }
        i += run;
    }
    out
}

/// `GetTimeFormatEx`'s `h`, `hh`, `H`, `HH`, `m`, `mm`, `s`, `ss`; a longer run is the
/// two-digit form.
fn time_token(c: char, run: usize, moment: &Moment) -> Option<String> {
    let value = match c {
        'h' => match moment.hour % 12 {
            0 => 12,
            hour => hour,
        },
        'H' => moment.hour,
        'm' => moment.minute,
        's' => moment.second,
        _ => return None,
    };
    Some(if run >= 2 {
        format!("{value:02}")
    } else {
        value.to_string()
    })
}

/// `GetDateFormatEx`'s `d`…`dddd`, `M`…`MMMM`, `y`, `yy`, `yyyy` (three or five `y` as four)
/// and `g`/`gg`.
fn date_token(c: char, run: usize, moment: &Moment, names: &Names) -> Option<String> {
    let month = (moment.month.clamp(1, 12) - 1) as usize;
    let weekday = (moment.weekday % 7) as usize;
    Some(match (c, run) {
        ('d', 1) => moment.day.to_string(),
        ('d', 2) => format!("{:02}", moment.day),
        ('d', 3) => names.short_days[weekday].clone(),
        ('d', _) => names.days[weekday].clone(),
        ('M', 1) => moment.month.to_string(),
        ('M', 2) => format!("{:02}", moment.month),
        ('M', 3) => names.short_months[month].clone(),
        ('M', _) => names.months[month].clone(),
        ('y', 1) => (moment.year.rem_euclid(100)).to_string(),
        ('y', 2) => format!("{:02}", moment.year.rem_euclid(100)),
        ('y', _) => format!("{:04}", moment.year),
        ('g', _) => names.era.clone(),
        _ => return None,
    })
}

/// `unescapeTimeFormat`: `\x01\x01` is the AM/PM string and a lone `\x01` its first character;
/// with no AM/PM string, every `\x01` goes.
fn unescape(text: &str, midday: &str) -> String {
    if midday.is_empty() {
        return text.chars().filter(|&c| c != ESCAPE).collect();
    }
    let first = midday.chars().next().unwrap_or_default();
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != ESCAPE {
            out.push(c);
        } else if chars.next_if_eq(&ESCAPE).is_some() {
            out.push_str(midday);
        } else {
            out.push(first);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english() -> Names {
        let list = |s: &str| s.split(',').map(str::to_string).collect::<Vec<_>>();
        Names {
            months: list("January,February,March,April,May,June,July,August,September,October,November,December")
                .try_into()
                .expect("twelve or seven names"),
            short_months: list("Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec")
                .try_into()
                .expect("twelve or seven names"),
            days: list("Sunday,Monday,Tuesday,Wednesday,Thursday,Friday,Saturday")
                .try_into()
                .expect("twelve or seven names"),
            short_days: list("Sun,Mon,Tue,Wed,Thu,Fri,Sat")
                .try_into()
                .expect("seven names"),
            am: "AM".into(),
            pm: "PM".into(),
            era: "A.D.".into(),
        }
    }

    const MOMENT: Moment = Moment {
        year: 2026,
        month: 3,
        day: 7,
        weekday: 6,
        hour: 15,
        minute: 4,
        second: 9,
    };

    #[test]
    fn the_default_format() {
        // config.xml's default, `Parameters.h` `_dateTimeFormat`.
        assert_eq!(
            format("yyyy-MM-dd HH:mm:ss", &MOMENT, &english()),
            "2026-03-07 15:04:09"
        );
    }

    #[test]
    fn every_token() {
        let names = english();
        let cases = [
            ("h:m:s", "3:4:9"),
            ("hh hhh", "03 03"),
            ("H HH", "15 15"),
            ("d dd ddd dddd ddddd", "7 07 Sat Saturday Saturday"),
            ("M MM MMM MMMM", "3 03 Mar March"),
            ("y yy yyy yyyy yyyyy", "26 26 2026 2026 2026"),
            ("g gg", "A.D. A.D."),
            ("tt t", "PM P"),
            ("ttt", "PMP"),
            ("x/,:", "x/,:"),
        ];
        for (format_string, expected) in cases {
            assert_eq!(
                format(format_string, &MOMENT, &names),
                expected,
                "{format_string}"
            );
        }
        let morning = Moment { hour: 0, ..MOMENT };
        assert_eq!(format("h tt", &morning, &names), "12 AM");
    }

    #[test]
    fn quotes_hold_text_for_one_pass_only() {
        let names = english();
        // Quoted text loses its quotes in the time pass; the date pass reads it again.
        assert_eq!(format("'Hm'", &MOMENT, &names), "Hm");
        // A `t` is escaped even in quotes.
        assert_eq!(format("'at' HH", &MOMENT, &names), "aP 15");
        // The time pass leaves one quote, which the date pass reads as an empty quoted text.
        assert_eq!(format("''''", &MOMENT, &names), "");
        // Quoted twice survives both passes.
        assert_eq!(format("'''d'''", &MOMENT, &names), "d");
    }

    #[test]
    fn no_midday_string_drops_the_escapes() {
        let names = Names {
            am: String::new(),
            pm: String::new(),
            ..english()
        };
        assert_eq!(format("HH tt", &MOMENT, &names), "15 ");
    }
}
