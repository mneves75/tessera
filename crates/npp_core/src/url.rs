//! Notepad++'s clickable-link detection (03-editing, URL-*): `Notepad_plus::addHotSpot` and the
//! scanners before it (`Notepad_plus.cpp:3323-3790` at v8.9.9). The scan runs over UTF-16 code
//! units, as Notepad++ does after `MultiByteToWideChar`, so a character outside ASCII before a
//! scheme counts as a delimiter just as it does there.

use std::ops::Range;
use std::sync::OnceLock;

/// The schemes Notepad++ always knows, before `uriCustomizedSchemes` (`:3401-3402`).
const BUILT_IN_SCHEMES: &str = "ftp:// http:// https:// mailto: file:// ";

fn parse_schemes(custom_schemes: &str) -> Vec<Vec<u16>> {
    BUILT_IN_SCHEMES
        .split(' ')
        .chain(custom_schemes.split(' '))
        .filter(|s| !s.is_empty())
        .map(|s| s.encode_utf16().collect())
        .collect()
}

fn default_schemes() -> &'static [Vec<u16>] {
    static DEFAULT: OnceLock<Vec<Vec<u16>>> = OnceLock::new();
    DEFAULT.get_or_init(|| parse_schemes(crate::formats::config::DEFAULT_URI_SCHEMES))
}

/// The byte ranges of `text` Notepad++ marks with `URL_INDIC`, in order. `custom_schemes` is
/// config.xml's `uriCustomizedSchemes` (`NppGUI::_uriSchemes`, default
/// [`crate::formats::config::DEFAULT_URI_SCHEMES`]).
pub fn find(text: &str, custom_schemes: &str) -> Vec<Range<usize>> {
    // `scan_to_start` only enters `is_scheme_supported` at `':'`, so text with no colon has no URL.
    if memchr::memchr(b':', text.as_bytes()).is_none() {
        return Vec::new();
    }
    let custom_buf;
    let schemes: &[Vec<u16>] = if custom_schemes == crate::formats::config::DEFAULT_URI_SCHEMES {
        default_schemes()
    } else {
        custom_buf = parse_schemes(custom_schemes);
        &custom_buf
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    // Byte offset of each UTF-16 unit, and of the end (`WideCharToMultiByte` of each segment).
    let mut byte_at = Vec::with_capacity(wide.len() + 1);
    for (offset, ch) in text.char_indices() {
        for _ in 0..ch.len_utf16() {
            byte_at.push(offset);
        }
    }
    byte_at.push(text.len());

    let mut found = Vec::new();
    let mut start = 0;
    // The loop of `addHotSpot` (`:3758-3777`).
    while start < wide.len() {
        let (is_url, len) = is_url(&wide, start, schemes);
        if len == 0 {
            break;
        }
        if is_url {
            found.push(byte_at[start]..byte_at[start + len]);
        }
        start += len;
    }
    found
}

/// config.xml's `URL` (`urlMode`, `NppConstants.h:232-240`): whether links are marked, whether the
/// mark is underlined, and its hover box (`Notepad_plus.cpp:3702-3704`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlMode {
    Disabled,
    NoUnderlineFg,
    UnderlineFg,
    NoUnderlineBg,
    UnderlineBg,
}

impl UrlMode {
    /// The mode `value` names; anything but 0-4 is `urlUnderLineFg`, the default the reader
    /// keeps (`Parameters.h:803`, `Parameters.cpp:6311-6336`).
    pub fn from_config(value: Option<&str>) -> Self {
        match value.and_then(|v| v.trim().parse::<i32>().ok()) {
            Some(0) => UrlMode::Disabled,
            Some(1) => UrlMode::NoUnderlineFg,
            Some(3) => UrlMode::NoUnderlineBg,
            Some(4) => UrlMode::UnderlineBg,
            _ => UrlMode::UnderlineFg,
        }
    }

    /// Links are marked and a double click opens them (`urlAction != urlDisable`).
    pub fn enabled(self) -> bool {
        self != UrlMode::Disabled
    }

    /// The mark is drawn: `INDIC_PLAIN`, not `INDIC_HIDDEN` (`:3703`).
    pub fn underlined(self) -> bool {
        matches!(self, UrlMode::UnderlineFg | UrlMode::UnderlineBg)
    }
}

/// The link of `text` (one line, Notepad++'s marks never cross one) that holds byte `at`, the end
/// included, as `SCN_DOUBLECLICK` checks the indicator's range (`NppNotification.cpp:380-387`).
pub fn at(text: &str, at: usize, custom_schemes: &str) -> Option<Range<usize>> {
    find(text, custom_schemes)
        .into_iter()
        .find(|range| range.start <= at && at <= range.end)
}

/// The schemes a double click opens without a question (CFG-DEV-8): the web, file transfer and
/// mail. Notepad++ hands every link to `ShellExecute` (`NppNotification.cpp:426`); on macOS a
/// `file://` link to a program, or a scheme an application registers, would start it.
const OPEN_ON_CLICK: [&str; 6] = [
    "http://", "https://", "ftp://", "ftps://", "sftp://", "mailto:",
];

/// Whether `link` opens on the click with no question (CFG-DEV-8); scheme case is ignored.
pub fn opens_on_click(link: &str) -> bool {
    OPEN_ON_CLICK.iter().any(|scheme| {
        link.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

fn is_scheme_start_char(c: u16) -> bool {
    u8::try_from(c).is_ok_and(|b| b.is_ascii_alphabetic())
}

/// `isUrlSchemeDelimiter` (`:3329-3335`).
fn is_scheme_delimiter(c: u16) -> bool {
    !u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// `isUrlTextChar` (`:3343-3384`).
fn is_text_char(c: u16) -> bool {
    if c <= u16::from(b' ') {
        return false;
    }
    !matches!(
        c,
        0x00A0 | 0x2002
            ..=0x200B
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
            | 0x22 // "
            | 0x23 // #
            | 0x3C // <
            | 0x3E // >
            | 0x7B // {
            | 0x7D // }
            | 0x3F // ?
            | 0x7F
    )
}

/// `isUrlQueryDelimiter` (`:3386-3397`).
fn is_query_delimiter(c: u16) -> bool {
    matches!(u8::try_from(c), Ok(b'&' | b'+' | b'=' | b';'))
}

/// `isUrlSchemeSupported` (`:3399-3414`): a prefix match, ignoring case.
fn is_scheme_supported(url: &[u16], schemes: &[Vec<u16>]) -> bool {
    schemes.iter().any(|scheme| {
        scheme.len() <= url.len() && scheme.iter().zip(url).all(|(a, b)| lower(*a) == lower(*b))
    })
}

fn lower(c: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
        c + 32
    } else {
        c
    }
}

/// `scanToUrlStart` (`:3424-3457`): `Some((distance, scheme length))` or the distance to the end.
fn scan_to_start(
    text: &[u16],
    start: usize,
    schemes: &[Vec<u16>],
) -> Result<(usize, usize), usize> {
    let mut in_scheme = false;
    let mut p0 = 0;
    for p in start..text.len() {
        if !in_scheme {
            if is_scheme_start_char(text[p]) && (p == 0 || is_scheme_delimiter(text[p - 1])) {
                p0 = p;
                in_scheme = true;
            }
        } else {
            if text[p] == u16::from(b':') && is_scheme_supported(&text[p0..], schemes) {
                return Ok((p0 - start, p - p0 + 1));
            }
            if !is_scheme_start_char(text[p]) {
                in_scheme = false;
            }
        }
    }
    Err(text.len() - start)
}

/// `scanToUrlEnd` (`:3474-3570`): the length from `start` to the URL's end.
fn scan_to_end(text: &[u16], start: usize) -> usize {
    enum S {
        HostAndPath,
        Query,
        QueryAfterDelimiter,
        QueryQuotes,
        QueryAfterQuotes,
        Fragment,
    }
    let mut s = S::HostAndPath;
    let mut quote = 0u16;
    for (p, &c) in text.iter().enumerate().skip(start) {
        let stop = match s {
            S::HostAndPath => {
                if c == u16::from(b'?') {
                    s = S::Query;
                    false
                } else if c == u16::from(b'#') {
                    s = S::Fragment;
                    false
                } else {
                    !is_text_char(c)
                }
            }
            S::Query => {
                if c == u16::from(b'#') {
                    s = S::Fragment;
                    false
                } else if is_query_delimiter(c) {
                    s = S::QueryAfterDelimiter;
                    false
                } else {
                    !is_text_char(c)
                }
            }
            S::QueryAfterDelimiter => {
                let close = match u8::try_from(c) {
                    Ok(q @ (b'\'' | b'"' | b'`')) => Some(q),
                    Ok(b'(') => Some(b')'),
                    Ok(b'[') => Some(b']'),
                    Ok(b'{') => Some(b'}'),
                    _ => None,
                };
                if let Some(close) = close {
                    quote = u16::from(close);
                    s = S::QueryQuotes;
                    false
                } else if is_text_char(c) {
                    s = S::Query;
                    false
                } else {
                    true
                }
            }
            S::QueryQuotes => {
                if c < u16::from(b' ') {
                    true
                } else {
                    if c == quote {
                        s = S::QueryAfterQuotes;
                    }
                    false
                }
            }
            S::QueryAfterQuotes => {
                if is_query_delimiter(c) {
                    s = S::QueryAfterDelimiter;
                    false
                } else {
                    true
                }
            }
            S::Fragment => c != u16::from(b'?') && !is_text_char(c),
        };
        if stop {
            return p - start;
        }
    }
    text.len() - start
}

/// `removeUnwantedTrailingCharFromEnclosedUrl` (`:3573-3581`).
fn trim_enclosed(text: &[u16], start: usize, len: &mut usize) {
    for &mark in b"'`" {
        let mark = u16::from(mark);
        if start > 0 && text[start - 1] == mark && text[start + *len - 1] == mark {
            *len -= 1;
        }
    }
}

/// `removeUnwantedTrailingCharFromUrl` (`:3584-3623`): one trailing character, `true` when one
/// went.
fn trim_trailing(url: &[u16], len: &mut usize) -> bool {
    let Some(l) = len.checked_sub(1).filter(|l| *l > 0) else {
        return false;
    };
    let last = url[l];
    if ".,:;?!#".encode_utf16().any(|c| c == last) {
        *len = l;
        return true;
    }
    for (close, open) in [(b')', b'('), (b']', b'[')] {
        let (close, open) = (u16::from(close), u16::from(open));
        if last != close {
            continue;
        }
        let mut count = 0usize;
        for &c in url[..l].iter().rev() {
            if c == close {
                count += 1;
            }
            if c == open {
                if count > 0 {
                    count -= 1;
                } else {
                    return false;
                }
            }
        }
        if count != 0 {
            return false;
        }
        *len = l;
        return true;
    }
    false
}

/// `InternetCrackUrl(url, len, 0, …)` (`:3646`), which Notepad++ needs to succeed. Tessera keeps
/// the one refusal Notepad++'s tests show (`verifyUrlDetection_1a`, `ftp://host:abc/…`): a port
/// in the authority that is not a decimal number up to 65535. Everything else WinINet would
/// accept is assumed accepted (unverified against the reference build).
fn cracks(url: &[u16], scheme_len: usize) -> bool {
    let rest = &url[scheme_len..];
    let Some(authority) = rest.strip_prefix(&[u16::from(b'/'), u16::from(b'/')]) else {
        return true;
    };
    let end = authority
        .iter()
        .position(|&c| matches!(u8::try_from(c), Ok(b'/' | b'\\' | b'?' | b'#')))
        .unwrap_or(authority.len());
    let authority = &authority[..end];
    let host = match authority.iter().rposition(|&c| c == u16::from(b'@')) {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    let port = if host.first() == Some(&u16::from(b'[')) {
        let Some(close) = host.iter().position(|&c| c == u16::from(b']')) else {
            return false;
        };
        let after = &host[close + 1..];
        if after.is_empty() {
            return true;
        }
        let Some(port) = after.strip_prefix(&[u16::from(b':')]) else {
            return false;
        };
        port
    } else {
        let Some(colon) = host.iter().position(|&c| c == u16::from(b':')) else {
            return true;
        };
        &host[colon + 1..]
    };
    port.iter()
        .all(|&c| u8::try_from(c).is_ok_and(|b| b.is_ascii_digit()))
        && String::from_utf16_lossy(port)
            .parse::<u32>()
            .map_or(port.is_empty(), |n| n <= 65535)
}

/// `isUrl` (`:3625-3666`): whether a URL starts at `start`, and the length of the segment it
/// covers either way (a URL, or the text up to the next candidate).
fn is_url(text: &[u16], start: usize, schemes: &[Vec<u16>]) -> (bool, usize) {
    let (dist, scheme_len) = match scan_to_start(text, start, schemes) {
        Ok(found) => found,
        Err(dist) => return (false, dist),
    };
    if dist > 0 {
        return (false, dist);
    }
    let mut len = scan_to_end(text, start + scheme_len);
    if len > 0 {
        len += scheme_len;
        if !cracks(&text[start..start + len], scheme_len) {
            // Skips the whole candidate (`:3657-3661`).
            return (false, len);
        }
        trim_enclosed(text, start, &mut len);
        while trim_trailing(&text[start..], &mut len) {}
        return (true, len);
    }
    let mut len = 1;
    while start + len < text.len() && is_scheme_start_char(text[start + len]) {
        len += 1;
    }
    (false, len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::config::DEFAULT_URI_SCHEMES;

    fn urls(text: &str) -> Vec<&str> {
        find(text, DEFAULT_URI_SCHEMES)
            .into_iter()
            .map(|r| &text[r])
            .collect()
    }

    /// `urlMode` 0-4, and the default for anything else (`Parameters.cpp:6311-6336`).
    #[test]
    fn url_modes_follow_the_config_value() {
        use UrlMode::*;
        let cases = [
            (Some("0"), Disabled, false, false),
            (Some("1"), NoUnderlineFg, true, false),
            (Some("2"), UnderlineFg, true, true),
            (Some("3"), NoUnderlineBg, true, false),
            (Some("4"), UnderlineBg, true, true),
            (Some("9"), UnderlineFg, true, true),
            (Some("x"), UnderlineFg, true, true),
            (None, UnderlineFg, true, true),
        ];
        for (value, mode, enabled, underlined) in cases {
            let got = UrlMode::from_config(value);
            assert_eq!(got, mode, "{value:?}");
            assert_eq!(
                (got.enabled(), got.underlined()),
                (enabled, underlined),
                "{value:?}"
            );
        }
    }

    /// The double click's range check takes both ends; a rejected link holds nothing.
    #[test]
    fn the_link_at_a_byte_includes_its_end() {
        let line = "go http://a.com/x now";
        assert_eq!(at(line, 3, DEFAULT_URI_SCHEMES), Some(3..17));
        assert_eq!(at(line, 17, DEFAULT_URI_SCHEMES), Some(3..17));
        assert_eq!(at(line, 2, DEFAULT_URI_SCHEMES), None);
        assert_eq!(at(line, 18, DEFAULT_URI_SCHEMES), None);
        assert_eq!(at("http://host:abc/x", 5, DEFAULT_URI_SCHEMES), None);
    }

    #[test]
    fn only_web_transfer_and_mail_links_open_on_the_click() {
        for link in [
            "http://a",
            "HTTPS://a",
            "ftp://a",
            "ftps://a",
            "sftp://a",
            "mailto:a@b",
        ] {
            assert!(opens_on_click(link), "{link}");
        }
        for link in [
            "file:///bin/sh",
            "svn://a",
            "steam://run/1",
            "smb://a",
            "http:",
            "",
        ] {
            assert!(!opens_on_click(link), "{link}");
        }
    }

    #[test]
    fn finds_urls_and_trims_what_notepad_plus_plus_trims() {
        assert_eq!(urls("see http://a.com/x."), ["http://a.com/x"]);
        assert_eq!(urls("(http://a.com/(b))"), ["http://a.com/(b)"]);
        assert_eq!(urls("'https://a.com'"), ["https://a.com"]);
        assert_eq!(urls("xhttp://a.com"), Vec::<&str>::new());
        assert_eq!(urls("ähttp://a.com"), ["http://a.com"]);
        assert_eq!(urls("git://h/p and svn://h"), ["git://h/p", "svn://h"]);
        assert_eq!(urls("ftp://host:abc/x"), Vec::<&str>::new());
        assert_eq!(urls("ftp://host:21/x"), ["ftp://host:21/x"]);
        assert_eq!(find("myscheme:x", "myscheme:"), vec![0..10]);
    }

    #[test]
    fn accepts_ipv6_bracketed_hosts_with_or_without_port() {
        assert_eq!(urls("see http://[::1]/ now"), ["http://[::1]/"]);
        assert_eq!(
            urls("see http://[::1]:8080/a?b=1 now"),
            ["http://[::1]:8080/a?b=1"]
        );
        assert_eq!(
            urls("https://[2001:db8::1]:443/"),
            ["https://[2001:db8::1]:443/"]
        );
        assert_eq!(urls("http://[::1]:abc/"), Vec::<&str>::new());
        assert_eq!(urls("http://[::1]:99999/"), Vec::<&str>::new());
        assert_eq!(urls("http://[::1/"), Vec::<&str>::new());
    }
}
