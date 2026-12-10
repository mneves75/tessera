//! The one resolver for a local Markdown link or image destination. The vault snapshot marks
//! the attachments an excluded note links with it, and Agents Notes' preview opens a note's
//! images with it, so a link names the same vault file in both (SECURITY.md residual 27).

use pulldown_cmark::Options;
use unicode_normalization::UnicodeNormalization as _;

/// The Markdown extensions Agents Notes' preview parses a note with. The vault snapshot reads a
/// note it leaves out with them, as well as with plain CommonMark, when it marks the attachments
/// such notes link (SECURITY.md residual 27). A clicked local Markdown link is first resolved
/// with [`resolve_link`]; the preview's other click paths (a clicked `[[wikilink]]`, and a local
/// link's `.md` and wikilink fallbacks) are its own.
pub fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_GFM
}

/// The vault path `destination` names from the folder `folder` (the note's folder, one entry per
/// segment, empty at the vault root): less its `#fragment` and `?query`, percent-decoded (only
/// `%` and two hex digits; bytes that are not UTF-8 become U+FFFD), in NFC, `.` and `..` applied.
///
/// `None` for a URL (a leading `//` or an RFC 3986 scheme such as `https:` or `mailto:`), a bare
/// anchor, a path led by `/` or `\` once decoded, or one that climbs out of the vault or names
/// its root. Any other colon is part of a file name. The preview and the snapshot both call this:
/// given the same folder and destination, both get the same vault-relative path.
pub fn resolve_link(folder: &[&str], destination: &str) -> Option<String> {
    let path = destination.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() || path.starts_with("//") || has_scheme(path) {
        return None;
    }
    let decoded = percent_decode_nfc(path);
    if decoded.starts_with(['/', '\\']) {
        return None;
    }
    let mut parts: Vec<&str> = folder.to_vec();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Whether `path` starts with `scheme:`, a scheme being an ASCII letter then letters, digits,
/// `+`, `-` or `.` (RFC 3986 section 3.1).
fn has_scheme(path: &str) -> bool {
    let Some((scheme, _)) = path.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn percent_decode_nfc(path: &str) -> String {
    String::from_utf8_lossy(&percent_decode(path))
        .nfc()
        .collect()
}

/// `text` with every `%` and two hex digits replaced by the byte they name; the rest as written.
pub(crate) fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                at += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    decoded
}

#[cfg(test)]
mod tests {
    use super::resolve_link;

    #[test]
    fn resolve_link_rejects_sneaky_traversal_and_protocol_urls() {
        assert_eq!(
            resolve_link(&["folder"], "../inside.md").as_deref(),
            Some("inside.md")
        );
        for bad in [
            "../../etc/passwd",
            "%2e%2e/%2e%2e/outside.md",
            "%2f/etc/passwd",
            "%5c%5cserver%5cshare",
            "//evil.example/payload.png",
            "https://user@evil.example/x.png#frag",
            "javascript:alert(1)",
            "#just-a-fragment",
        ] {
            assert_eq!(resolve_link(&["folder"], bad), None, "{bad}");
        }
        assert_eq!(resolve_link(&[], "../outside.md"), None);
        assert_eq!(
            resolve_link(&["folder"], "img/pic.png?v=1#top").as_deref(),
            Some("folder/img/pic.png")
        );
    }
}
