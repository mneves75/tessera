use unicode_normalization::char::{decompose_canonical, is_combining_mark};

use crate::index::{Entry, Index};
use crate::meta::PathList;
use crate::vault::Note;

/// 12-word inline bitmask signature (256-bit byte mask + 512-bit trigram filter).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SearchSig {
    words: [u64; 12],
}

#[inline]
fn trigram_bit(packed_le: u32) -> usize {
    ((packed_le.wrapping_mul(0x9E37_79B1) >> 23) & 511) as usize
}

impl SearchSig {
    pub(crate) fn from_folded(folded_title: &str, folded_body: &str) -> Self {
        let mut words = [0u64; 12];
        for text in [folded_title.as_bytes(), folded_body.as_bytes()] {
            let mut packed = 0u32;
            let mut run = 0u8;
            for &b in text {
                words[usize::from(b >> 6)] |= 1u64 << (b & 63);
                if b <= b' ' {
                    run = 0;
                    continue;
                }
                // Little-endian 24-bit window: b0 | (b1 << 8) | (b2 << 16).
                packed = (packed >> 8) | (u32::from(b) << 16);
                if run < 2 {
                    run += 1;
                } else {
                    let bit = trigram_bit(packed);
                    words[4 + (bit >> 6)] |= 1u64 << (bit & 63);
                }
            }
        }
        Self { words }
    }
}

struct QueryMask {
    checks: Vec<(usize, u64)>,
}

impl QueryMask {
    fn from_words(words: &[&str]) -> Self {
        let mut sig = [0u64; 12];
        for &word in words {
            let bytes = word.as_bytes();
            let mut packed = 0u32;
            let mut run = 0u8;
            for &b in bytes {
                sig[usize::from(b >> 6)] |= 1u64 << (b & 63);
                if b <= b' ' {
                    run = 0;
                    continue;
                }
                packed = (packed >> 8) | (u32::from(b) << 16);
                if run < 2 {
                    run += 1;
                } else {
                    let bit = trigram_bit(packed);
                    sig[4 + (bit >> 6)] |= 1u64 << (bit & 63);
                }
            }
        }
        let mut checks = Vec::new();
        for (idx, &mask) in sig.iter().enumerate().skip(4) {
            if mask != 0 {
                checks.push((idx, mask));
            }
        }
        for (idx, &mask) in sig.iter().take(4).enumerate() {
            if mask != 0 {
                checks.push((idx, mask));
            }
        }
        Self { checks }
    }

    #[inline]
    fn matches(&self, sig: &SearchSig) -> bool {
        self.checks
            .iter()
            .all(|&(idx, mask)| (sig.words[idx] & mask) == mask)
    }
}

/// Fast 1-char fold for U+00C0..=U+00FF (`None` falls back to canonical decomposition).
const LATIN1_FOLD: [Option<u8>; 64] = [
    Some(b'a'), // À U+00C0
    Some(b'a'), // Á
    Some(b'a'), // Â
    Some(b'a'), // Ã
    Some(b'a'), // Ä
    Some(b'a'), // Å
    None,       // Æ
    Some(b'c'), // Ç
    Some(b'e'), // È
    Some(b'e'), // É
    Some(b'e'), // Ê
    Some(b'e'), // Ë
    Some(b'i'), // Ì
    Some(b'i'), // Í
    Some(b'i'), // Î
    Some(b'i'), // Ï
    None,       // Ð
    Some(b'n'), // Ñ
    Some(b'o'), // Ò
    Some(b'o'), // Ó
    Some(b'o'), // Ô
    Some(b'o'), // Õ
    Some(b'o'), // Ö
    None,       // ×
    None,       // Ø
    Some(b'u'), // Ù
    Some(b'u'), // Ú
    Some(b'u'), // Û
    Some(b'u'), // Ü
    Some(b'y'), // Ý
    None,       // Þ
    None,       // ß
    Some(b'a'), // à U+00E0
    Some(b'a'), // á
    Some(b'a'), // â
    Some(b'a'), // ã
    Some(b'a'), // ä
    Some(b'a'), // å
    None,       // æ
    Some(b'c'), // ç
    Some(b'e'), // è
    Some(b'e'), // é
    Some(b'e'), // ê
    Some(b'e'), // ë
    Some(b'i'), // ì
    Some(b'i'), // í
    Some(b'i'), // î
    Some(b'i'), // ï
    None,       // ð
    Some(b'n'), // ñ
    Some(b'o'), // ò
    Some(b'o'), // ó
    Some(b'o'), // ô
    Some(b'o'), // õ
    Some(b'o'), // ö
    None,       // ÷
    None,       // ø
    Some(b'u'), // ù
    Some(b'u'), // ú
    Some(b'u'), // û
    Some(b'u'), // ü
    Some(b'y'), // ý
    None,       // þ
    Some(b'y'), // ÿ U+00FF
];

fn fold_non_ascii(c: char, folded: &mut String) {
    let code = u32::from(c);
    if (0xC0..=0xFF).contains(&code)
        && let Some(ascii) = LATIN1_FOLD[(code - 0xC0) as usize]
    {
        folded.push(char::from(ascii));
        return;
    }
    decompose_canonical(c, |part| {
        for lower in part.to_lowercase() {
            if !is_combining_mark(lower) {
                folded.push(lower);
            }
        }
    });
}

/// Lowercase text with its diacritics removed (NFD, then the combining marks dropped), so
/// "Ação" and "acao" compare equal.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    // Per-character decomposition is NFD without its reordering of combining marks, which are
    // dropped anyway.
    let mut folded = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if b.is_ascii_uppercase() {
                folded.push(char::from(b + 32));
                i += 1;
            } else {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i] < 0x80 && !bytes[i].is_ascii_uppercase() {
                    i += 1;
                }
                folded.push_str(&text[start..i]);
            }
        } else {
            let c = text[i..].chars().next().unwrap_or('\0');
            fold_non_ascii(c, &mut folded);
            i += c.len_utf8();
        }
    }
    folded
}

fn in_folder(folder: &str, scope: Option<&str>) -> bool {
    let Some(scope) = scope.map(|scope| scope.trim_matches('/')) else {
        return true;
    };
    scope.is_empty()
        || folder == scope
        || folder
            .strip_prefix(scope)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[inline]
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    if nlen > haystack.len() {
        return false;
    }
    if nlen == 1 {
        return haystack.contains(&needle[0]);
    }
    let first = needle[0];
    let last_idx = nlen - 1;
    let last = needle[last_idx];
    let middle = &needle[1..last_idx];
    let limit = haystack.len() - nlen;
    let mut pos = 0;
    while pos <= limit {
        let Some(offset) = haystack[pos..=limit].iter().position(|&b| b == first) else {
            return false;
        };
        let start = pos + offset;
        if haystack[start + last_idx] == last && haystack[start + 1..start + last_idx] == *middle {
            return true;
        }
        pos = start + 1;
    }
    false
}

#[inline]
fn entry_matches(entry: &Entry, words: &[&str]) -> bool {
    words.iter().all(|word| {
        let needle = word.as_bytes();
        // Delegate longer needles to Rust's guaranteed linear-time Two-Way `str::contains` so
        // adversarial repetitive inputs cannot hit O(N*M) comparison behavior.
        if needle.len() > 16 {
            entry.folded_title.contains(word) || entry.folded_body.contains(word)
        } else {
            contains_bytes(entry.folded_title.as_bytes(), needle)
                || contains_bytes(entry.folded_body.as_bytes(), needle)
        }
    })
}

impl Index {
    /// The notes whose title or text holds every word of `query`, ignoring case and diacritics,
    /// within `folder` and its subfolders when given. Pinned notes come first, then the most
    /// recently modified. An empty query lists every note in scope.
    pub fn search(&self, query: &str, folder: Option<&str>, pins: &PathList) -> Vec<&Note> {
        let has_pins = pins.paths().next().is_some();
        let folded = fold(query);
        let words: Vec<&str> = folded.split_whitespace().collect();
        let query_mask = (!words.is_empty()).then(|| QueryMask::from_words(&words));

        let mut pinned_hits = Vec::new();
        let mut unpinned_hits = Vec::new();
        for &(id, ref sig) in &self.by_modified {
            if let Some(ref mask) = query_mask
                && !mask.matches(sig)
            {
                continue;
            }
            let Some(entry) = self.entry(id) else {
                continue;
            };
            if !in_folder(&entry.note.folder, folder) {
                continue;
            }
            if !words.is_empty() && !entry_matches(entry, &words) {
                continue;
            }
            if has_pins && pins.contains(&entry.note.path) {
                pinned_hits.push(&entry.note);
            } else {
                unpinned_hits.push(&entry.note);
            }
        }
        if pinned_hits.is_empty() {
            unpinned_hits
        } else {
            pinned_hits.extend(unpinned_hits);
            pinned_hits
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_fold(text: &str) -> String {
        let mut folded = String::with_capacity(text.len());
        for c in text.chars() {
            decompose_canonical(c, |part| {
                for lower in part.to_lowercase() {
                    if !is_combining_mark(lower) {
                        folded.push(lower);
                    }
                }
            });
        }
        folded
    }

    #[test]
    fn fast_fold_matches_reference_decomposition() {
        for code in 0u32..=0x02FF {
            if let Some(c) = char::from_u32(code) {
                let mut buf = [0u8; 4];
                let s = c.encode_utf8(&mut buf);
                assert_eq!(fold(s), reference_fold(s), "code U+{code:04X}");
            }
        }
        let mixed = "AÇÃO Reunião Café Æsop ẞ ß Ð Ø Þ a\u{0301}b Ωmega αβγ";
        assert_eq!(fold(mixed), reference_fold(mixed));
    }

    #[test]
    fn search_sig_is_lossless_for_folded_substrings() {
        let title = fold("Nota 1234 Ação");
        let body = fold("Corpo com reunião e orçamento.\nOutra linha com xyz.");
        let sig = SearchSig::from_folded(&title, &body);
        for hit in ["1234", "acao", "euni", "orcam", "xyz", "o", "xy"] {
            assert!(QueryMask::from_words(&[hit]).matches(&sig), "{hit}");
        }
        assert!(!QueryMask::from_words(&["zzz"]).matches(&sig));
    }
}
