//! Scintilla's non-regex `Document::FindText` in a UTF-8 document
//! (`scintilla/src/Document.cxx:2352-2490`), its word test (`IsWordAt`, `:2229-2290`) and the
//! position helpers they call, over the bytes of the Notepad++ view.
//!
//! Positions are signed, as Scintilla's are: Notepad++ starts an upward search at −1. A byte
//! read outside the text is 0 (`SplitView::CharAt`, `CellBuffer.h:63-71`), and a match may end
//! there: `a` followed by NUL matches at the last `a` of a document, one byte past its end,
//! because the forward scan tests its candidate against the search end only before `memchr`
//! (`:2394-2404`).

use std::sync::OnceLock;

use npp_regex::Parts;

use super::tables::{CATEGORY_RANGES, FOLD};

/// One search's bytes and how to compare them.
pub(super) struct Find<'a> {
    pub text: Parts<'a>,
    pub search: &'a [u8],
    pub match_case: bool,
    pub whole_word: bool,
}

/// For each ASCII byte `a`, the bitmask of UTF-8 lead bytes `0x80..=0xFF` (bit `lead - 0x80`)
/// that start some non-ASCII code point whose `FOLD` output begins with `a`.
fn non_ascii_lead_masks() -> &'static [u128; 128] {
    static MASKS: OnceLock<[u128; 128]> = OnceLock::new();
    MASKS.get_or_init(|| {
        let mut masks = [0u128; 128];
        let mut buf = [0u8; 4];
        for (cp, folded_str) in FOLD {
            if cp >= 0x80
                && let Some(&first) = folded_str.as_bytes().first()
                && first < 0x80
                && let Some(ch) = char::from_u32(cp)
            {
                let utf8 = ch.encode_utf8(&mut buf).as_bytes();
                masks[usize::from(first)] |= 1u128 << (utf8[0] - 0x80);
            }
        }
        masks
    })
}

/// Bitmask of ASCII bytes `0..128` that appear ANYWHERE in the `FOLD` output of any non-ASCII
/// code point (e.g. `'s'` from `ß`/`ſ`, `'k'` from `K`, `'i'`/`'l'` from `ﬁ`/`ﬂ`). Any ASCII byte
/// NOT in this mask can only ever match a single ASCII byte in the document.
fn non_ascii_any_byte_mask() -> u128 {
    static MASK: OnceLock<u128> = OnceLock::new();
    *MASK.get_or_init(|| {
        let mut mask = 0u128;
        for (cp, folded_str) in FOLD {
            if cp >= 0x80 {
                for &b in folded_str.as_bytes() {
                    if b < 0x80 {
                        mask |= 1u128 << b;
                    }
                }
            }
        }
        mask
    })
}

/// Rough rarity rank for choosing the best SIMD anchor byte in a case-insensitive ASCII search
/// (lower = rarer = better filter; non-alphabetic symbols and rare letters beat vowels/common letters).
#[inline]
fn ascii_rarity(b: u8) -> u8 {
    match b {
        b' ' | b'e' | b't' | b'a' | b'o' | b'i' | b'n' | b's' | b'r' => 5,
        b'h' | b'l' | b'd' | b'c' | b'u' | b'm' => 4,
        b'f' | b'p' | b'g' | b'w' | b'y' | b'b' => 3,
        b'v' | b'k' | b'x' | b'j' | b'q' | b'z' => 2,
        b'0'..=b'9' => 1,
        _ => 0,
    }
}

/// Rarity rank for exact byte search (lower = rarer): non-ASCII and control/symbol bytes rank
/// rarest, followed by uppercase letters, digits, rare lowercase, and common lowercase/space.
#[inline]
fn exact_byte_rarity(b: u8) -> u8 {
    if b >= 0x80 {
        return 0;
    }
    if b.is_ascii_uppercase() {
        return 2;
    }
    match b {
        b' ' | b'e' | b't' | b'a' | b'o' | b'i' | b'n' | b's' | b'r' => 6,
        b'h' | b'l' | b'd' | b'c' | b'u' | b'm' => 5,
        b'f' | b'p' | b'g' | b'w' | b'y' | b'b' => 4,
        b'v' | b'k' | b'x' | b'j' | b'q' | b'z' => 3,
        b'0'..=b'9' => 2,
        _ => 1,
    }
}

/// Picks `(rare_idx, guard_idx)` in a needle of length >= 2 for single-byte SIMD scanning with
/// a one-byte rejection guard before full comparison.
#[inline]
fn pick_exact_anchor(needle: &[u8]) -> (usize, usize) {
    let mut rare_idx = 0usize;
    let mut rare_rank = exact_byte_rarity(needle[0]);
    for (i, &b) in needle.iter().enumerate().skip(1) {
        let rank = exact_byte_rarity(b);
        if rank < rare_rank {
            rare_rank = rank;
            rare_idx = i;
        }
    }
    let rare_byte = needle[rare_idx];
    let mut guard_idx = if rare_idx == 0 { 1 } else { 0 };
    let mut guard_key = (
        u8::from(needle[guard_idx] == rare_byte),
        exact_byte_rarity(needle[guard_idx]),
    );
    for (i, &b) in needle.iter().enumerate() {
        if i == rare_idx {
            continue;
        }
        let key = (u8::from(b == rare_byte), exact_byte_rarity(b));
        if key < guard_key {
            guard_key = key;
            guard_idx = i;
        }
    }
    (rare_idx, guard_idx)
}

/// SIMD anchor strategy for case-insensitive search.
#[derive(Clone, Copy)]
enum CiAnchor {
    /// Every byte in `0..=offset` is guaranteed 1-byte ASCII, so `needle[offset]` sits at exact
    /// offset `pos + offset` in any match.
    Exact { offset: usize, lower: u8, upper: u8 },
    /// `needle[offset]` (`offset >= 1`) cannot come from any non-ASCII fold, so in any match it
    /// appears at `hit` with `pos` in `[hit - 4 * offset ..= hit - 1]`.
    Windowed { offset: usize, lower: u8, upper: u8 },
    /// No pure-ASCII anchor byte available; fall back to first-byte / lead-byte scan.
    None,
}

/// Precomputed case-insensitive filter shared by forward and backward scans.
struct CiQuery {
    search: Vec<u8>,
    first_fold: u8,
    first_lead_mask: u128,
    anchor: CiAnchor,
}

impl CiQuery {
    fn new(needle: &[u8]) -> Self {
        let search = fold_search(needle);
        let first_fold = search[0];
        let lead_masks = non_ascii_lead_masks();
        let first_lead_mask = if first_fold < 0x80 {
            lead_masks[usize::from(first_fold)]
        } else {
            u128::MAX
        };
        let prefix_safe = search
            .iter()
            .take_while(|&&b| b < 0x80 && lead_masks[usize::from(b)] == 0)
            .count();
        let anchor = if prefix_safe > 0 {
            let best = (0..prefix_safe)
                .min_by_key(|&i| {
                    let b = search[i];
                    // Prefer single-byte `memchr` (no uppercase twin) at equal rarity.
                    let twin = u8::from(b != b.to_ascii_uppercase());
                    (ascii_rarity(b), twin)
                })
                .unwrap_or(0);
            let lower = search[best];
            CiAnchor::Exact {
                offset: best,
                lower,
                upper: lower.to_ascii_uppercase(),
            }
        } else {
            let any_mask = non_ascii_any_byte_mask();
            let best = (1..search.len().min(8))
                .filter(|&i| {
                    let b = search[i];
                    b < 0x80 && (any_mask & (1u128 << b)) == 0
                })
                .min_by_key(|&i| {
                    let b = search[i];
                    let twin = u8::from(b != b.to_ascii_uppercase());
                    (ascii_rarity(b), twin, i)
                });
            match best {
                Some(offset) => {
                    let lower = search[offset];
                    CiAnchor::Windowed {
                        offset,
                        lower,
                        upper: lower.to_ascii_uppercase(),
                    }
                }
                None => CiAnchor::None,
            }
        };
        Self {
            search,
            first_fold,
            first_lead_mask,
            anchor,
        }
    }
}

impl Find<'_> {
    /// `Document::FindText` without `SCFIND_REGEXP`: the start of the match and its length, or
    /// `None` (−1). An empty search returns `min_pos` with length 0 (`:2354-2355`).
    pub fn run(&self, min_pos: isize, max_pos: isize) -> Option<(isize, isize)> {
        let length_find = self.search.len() as isize;
        if length_find == 0 {
            return (min_pos >= 0).then_some((min_pos, 0));
        }
        let forward = min_pos <= max_pos;
        let increment = if forward { 1 } else { -1 };
        let start_pos = self.move_outside_char(min_pos, increment, false);
        let end_pos = self.move_outside_char(max_pos, increment, false);
        let limit_pos = start_pos.max(end_pos);
        let pos = if forward {
            start_pos
        } else {
            self.next_position(start_pos, increment)
        };
        let (before_str, after_str) = self.text.slices(0..self.text.len());
        let before = before_str.as_bytes();
        let after = after_str.as_bytes();
        let split = before.len() as isize;

        match (self.match_case, forward) {
            (true, true) => self.run_match_case_forward(
                before,
                after,
                split,
                pos,
                end_pos,
                limit_pos,
                length_find,
            ),
            (true, false) => self.run_match_case_backward(
                before,
                after,
                split,
                pos,
                end_pos,
                limit_pos,
                length_find,
            ),
            (false, true) => self.run_ci_forward(before, after, split, pos, end_pos, limit_pos),
            (false, false) => self.run_ci_backward(before, after, split, pos, end_pos, limit_pos),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_match_case_forward(
        &self,
        before: &[u8],
        after: &[u8],
        split: isize,
        mut pos: isize,
        end_pos: isize,
        limit_pos: isize,
        length_find: isize,
    ) -> Option<(isize, isize)> {
        const FALLBACK_MISSES: usize = 64;
        let end_search = end_pos - length_find + 1;
        let first = self.search[0];
        if !is_trail(first) {
            if self.search.len() >= 2 && !self.search.contains(&0) && pos < end_search {
                let (rare_idx, guard_idx) = pick_exact_anchor(self.search);
                let rare_off = rare_idx as isize;
                let rare_byte = self.search[rare_idx];
                let guard_off = guard_idx as isize;
                let guard_byte = self.search[guard_idx];
                let hi = (end_search + rare_off).min(limit_pos);
                let mut misses = 0usize;
                while pos < end_search {
                    let scan_from = pos + rare_off;
                    if scan_from >= hi {
                        break;
                    }
                    let Some(hit) = find_byte_slices(before, after, rare_byte, scan_from, hi)
                    else {
                        break;
                    };
                    let cand = hit - rare_off;
                    if byte_slices(before, after, split, cand + guard_off) == guard_byte
                        && match_bytes_at(self, before, after, split, cand, self.search)
                        && self.word_options(cand, length_find)
                    {
                        return Some((cand, length_find));
                    }
                    pos = cand + 1;
                    misses += 1;
                    if misses == FALLBACK_MISSES && pos < end_search {
                        let finder = memchr::memmem::Finder::new(self.search);
                        let bridge =
                            build_gap_bridge(before, after, split as usize, self.search.len());
                        while pos < end_search {
                            let Some(found) = find_needle_slices(
                                &finder,
                                before,
                                after,
                                split,
                                self.search,
                                bridge.as_ref().map(|(base, buf)| (*base, buf.as_slice())),
                                pos,
                                end_search,
                                limit_pos,
                            ) else {
                                break;
                            };
                            if self.word_options(found, length_find) {
                                return Some((found, length_find));
                            }
                            pos = found + 1;
                        }
                        break;
                    }
                }
                // Preserve Scintilla's `Document.cxx:2393-2406` boundary quirk: when the loop
                // enters with `pos < end_search` and no match existed in `[orig_pos, end_search)`,
                // Scintilla still inspects the first `first` byte in `[end_search, limit_pos)`
                // unless a failed `first` at `end_search - 1` already pushed `pos` to `end_search`.
                if end_pos < self.len()
                    && byte_slices(before, after, split, end_search - 1) != first
                    && let Some(found) =
                        find_byte_slices(before, after, first, end_search, limit_pos)
                    && match_bytes_at(self, before, after, split, found, self.search)
                    && self.word_options(found, length_find)
                {
                    return Some((found, length_find));
                }
                return None;
            }
            // memchr + compare (:2393-2406): the candidate is not checked against end_search.
            while pos < end_search {
                let Some(found) = find_byte_slices(before, after, first, pos, limit_pos) else {
                    break;
                };
                pos = found;
                let rest = match_bytes_at(self, before, after, split, pos, self.search);
                if rest && self.word_options(pos, length_find) {
                    return Some((pos, length_find));
                }
                pos += 1;
            }
            return None;
        }
        while pos < end_search {
            let lead = self.at(pos);
            if lead == first {
                let found = pos + length_find <= limit_pos
                    && match_bytes_at(self, before, after, split, pos, self.search);
                if found && self.word_options(pos, length_find) {
                    return Some((pos, length_find));
                }
            }
            if lead < 0x80 {
                pos += 1;
            } else if !self.next_character(&mut pos, 1) {
                break;
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn run_match_case_backward(
        &self,
        before: &[u8],
        after: &[u8],
        split: isize,
        mut pos: isize,
        end_pos: isize,
        limit_pos: isize,
        length_find: isize,
    ) -> Option<(isize, isize)> {
        const FALLBACK_MISSES: usize = 64;
        let first = self.search[0];
        if !is_trail(first) {
            let mut end_excl = (pos.min(limit_pos - length_find) + 1).min(self.len());
            if self.search.len() >= 2 && !self.search.contains(&0) && end_pos < end_excl {
                let (rare_idx, guard_idx) = pick_exact_anchor(self.search);
                let rare_off = rare_idx as isize;
                let rare_byte = self.search[rare_idx];
                let guard_off = guard_idx as isize;
                let guard_byte = self.search[guard_idx];
                let lo = end_pos + rare_off;
                let mut hi = (end_excl + rare_off).min(limit_pos);
                let mut misses = 0usize;
                while lo < hi {
                    let Some(hit) = rfind_byte_slices(before, after, rare_byte, lo, hi) else {
                        break;
                    };
                    let cand = hit - rare_off;
                    if byte_slices(before, after, split, cand + guard_off) == guard_byte
                        && match_bytes_at(self, before, after, split, cand, self.search)
                        && self.word_options(cand, length_find)
                    {
                        return Some((cand, length_find));
                    }
                    hi = hit;
                    misses += 1;
                    if misses == FALLBACK_MISSES && end_pos < cand {
                        end_excl = cand;
                        let finder = memchr::memmem::FinderRev::new(self.search);
                        let bridge =
                            build_gap_bridge(before, after, split as usize, self.search.len());
                        while end_pos < end_excl {
                            let Some(found) = rfind_needle_slices(
                                &finder,
                                before,
                                after,
                                split,
                                self.search,
                                bridge.as_ref().map(|(base, buf)| (*base, buf.as_slice())),
                                end_pos,
                                end_excl,
                                limit_pos,
                            ) else {
                                break;
                            };
                            if self.word_options(found, length_find) {
                                return Some((found, length_find));
                            }
                            end_excl = found;
                        }
                        return None;
                    }
                }
                return None;
            }
            while end_pos < end_excl {
                let Some(found) = rfind_byte_slices(before, after, first, end_pos, end_excl) else {
                    break;
                };
                if match_bytes_at(self, before, after, split, found, self.search)
                    && self.word_options(found, length_find)
                {
                    return Some((found, length_find));
                }
                end_excl = found;
            }
            return None;
        }
        while pos >= end_pos {
            let lead = self.at(pos);
            if lead == first {
                let found = pos + length_find <= limit_pos
                    && match_bytes_at(self, before, after, split, pos, self.search);
                if found && self.word_options(pos, length_find) {
                    return Some((pos, length_find));
                }
            }
            if !self.next_character(&mut pos, -1) {
                break;
            }
        }
        None
    }

    fn run_ci_forward(
        &self,
        before: &[u8],
        after: &[u8],
        split: isize,
        mut pos: isize,
        end_pos: isize,
        limit_pos: isize,
    ) -> Option<(isize, isize)> {
        // Case-insensitive UTF-8 (:2436-2490). Fold leaves room past lenSearch; the memcmp then
        // compares against zero bytes there, which a folded character never is.
        let ci = CiQuery::new(self.search);
        match ci.anchor {
            CiAnchor::Exact {
                offset,
                lower,
                upper,
            } => {
                let off = offset as isize;
                while pos < end_pos {
                    let scan_from = pos + off;
                    if scan_from >= limit_pos {
                        break;
                    }
                    let Some(hit) =
                        find_ascii_ci_slices(before, after, lower, upper, scan_from, limit_pos)
                    else {
                        break;
                    };
                    let cand = hit - off;
                    if cand >= end_pos {
                        break;
                    }
                    let (matched, index_document) =
                        self.match_folded_at(before, after, split, cand, limit_pos, &ci.search);
                    if matched && self.word_options(cand, index_document - cand) {
                        return Some((cand, index_document - cand));
                    }
                    pos = cand + 1;
                }
                return None;
            }
            CiAnchor::Windowed {
                offset,
                lower,
                upper,
            } => {
                let max_back = (4 * offset) as isize;
                let mut scan_from = pos + 1;
                let mut checked_up_to = pos;
                while checked_up_to < end_pos && scan_from < limit_pos {
                    let Some(hit) =
                        find_ascii_ci_slices(before, after, lower, upper, scan_from, limit_pos)
                    else {
                        break;
                    };
                    let win_lo = (hit - max_back).max(checked_up_to);
                    let win_hi = hit.min(end_pos);
                    let mut cand = win_lo;
                    while cand < win_hi {
                        let lead = byte_slices(before, after, split, cand);
                        if !is_trail(lead) {
                            let (matched, index_document) = self
                                .match_folded_at(before, after, split, cand, limit_pos, &ci.search);
                            if matched && self.word_options(cand, index_document - cand) {
                                return Some((cand, index_document - cand));
                            }
                        }
                        cand += 1;
                    }
                    checked_up_to = checked_up_to.max(win_hi);
                    scan_from = hit + 1;
                }
                return None;
            }
            CiAnchor::None => {}
        }
        while pos < end_pos {
            if ci.first_fold < 0x80 {
                let Some(found) = scan_ci_candidate(
                    before,
                    after,
                    ci.first_fold,
                    ci.first_lead_mask,
                    pos,
                    end_pos,
                ) else {
                    break;
                };
                pos = found;
            }

            let (matched, index_document) =
                self.match_folded_at(before, after, split, pos, limit_pos, &ci.search);
            if matched && self.word_options(pos, index_document - pos) {
                return Some((pos, index_document - pos));
            }

            let lead = byte_slices(before, after, split, pos);
            let width_first = if lead < 0x80 {
                1
            } else {
                let (bytes, len) = char_bytes_slices(before, after, split, pos, lead);
                classify(&bytes[..len]).1 as isize
            };
            pos += width_first;
        }
        None
    }

    fn run_ci_backward(
        &self,
        before: &[u8],
        after: &[u8],
        split: isize,
        pos: isize,
        end_pos: isize,
        limit_pos: isize,
    ) -> Option<(isize, isize)> {
        let ci = CiQuery::new(self.search);
        let mut end_excl = (pos + 1).min(limit_pos);
        match ci.anchor {
            CiAnchor::Exact {
                offset,
                lower,
                upper,
            } => {
                let off = offset as isize;
                let lo_anchor = end_pos + off;
                let mut hi_anchor = (end_excl + off).min(limit_pos);
                while lo_anchor < hi_anchor {
                    let Some(hit) =
                        rfind_ascii_ci_slices(before, after, lower, upper, lo_anchor, hi_anchor)
                    else {
                        break;
                    };
                    let cand = hit - off;
                    let (matched, index_document) =
                        self.match_folded_at(before, after, split, cand, limit_pos, &ci.search);
                    if matched && self.word_options(cand, index_document - cand) {
                        return Some((cand, index_document - cand));
                    }
                    hi_anchor = hit;
                }
                return None;
            }
            CiAnchor::Windowed {
                offset,
                lower,
                upper,
            } => {
                let max_back = (4 * offset) as isize;
                let lo_anchor = end_pos + 1;
                let mut hi_anchor = (end_excl - 1 + max_back + 1).min(limit_pos);
                let mut checked_down_to = end_excl;
                while lo_anchor < hi_anchor && end_pos < checked_down_to {
                    let Some(hit) =
                        rfind_ascii_ci_slices(before, after, lower, upper, lo_anchor, hi_anchor)
                    else {
                        break;
                    };
                    let win_hi = hit.min(checked_down_to);
                    let win_lo = (hit - max_back).max(end_pos);
                    let mut cand = win_hi;
                    while cand > win_lo {
                        cand -= 1;
                        let lead = byte_slices(before, after, split, cand);
                        if !is_trail(lead) {
                            let (matched, index_document) = self
                                .match_folded_at(before, after, split, cand, limit_pos, &ci.search);
                            if matched && self.word_options(cand, index_document - cand) {
                                return Some((cand, index_document - cand));
                            }
                        }
                    }
                    checked_down_to = checked_down_to.min(win_lo);
                    hi_anchor = hit;
                }
                return None;
            }
            CiAnchor::None => {}
        }
        while end_pos < end_excl {
            let found = if ci.first_fold < 0x80 {
                rscan_ci_candidate(
                    before,
                    after,
                    ci.first_fold,
                    ci.first_lead_mask,
                    end_pos,
                    end_excl,
                )
            } else {
                rscan_non_ascii_candidate(before, after, end_pos, end_excl)
            };
            let Some(found) = found else {
                break;
            };
            let (matched, index_document) =
                self.match_folded_at(before, after, split, found, limit_pos, &ci.search);
            if matched && self.word_options(found, index_document - found) {
                return Some((found, index_document - found));
            }
            end_excl = found;
        }
        None
    }

    fn match_folded_at(
        &self,
        before: &[u8],
        after: &[u8],
        split: isize,
        pos: isize,
        limit_pos: isize,
        search: &[u8],
    ) -> (bool, isize) {
        let mut index_document = pos;
        let mut index_search = 0;
        let mut matches = true;
        while index_search < search.len() {
            let lead = byte_slices(before, after, split, index_document);
            let mut width = 1;
            let mut flat = 1;
            if lead < 0x80 {
                if index_document + 1 > limit_pos {
                    break;
                }
                matches = search[index_search] == lead.to_ascii_lowercase();
            } else {
                let (bytes, len) = char_bytes_slices(before, after, split, index_document, lead);
                let (valid, w, cp) = classify_decode(&bytes[..len]);
                width = w as isize;
                if index_document + width > limit_pos {
                    break;
                }
                if let Some(text) = valid.then(|| folded(cp)).flatten() {
                    let fb = text.as_bytes();
                    flat = fb.len();
                    matches = search.get(index_search..index_search + flat) == Some(fb);
                } else {
                    flat = w;
                    matches = search.get(index_search..index_search + flat) == Some(&bytes[..w]);
                }
            }
            if !matches {
                break;
            }
            index_document += width;
            index_search += flat;
        }
        (matches && index_search == search.len(), index_document)
    }

    fn len(&self) -> isize {
        self.text.len() as isize
    }

    /// `CellBuffer::CharAt`: 0 outside the text.
    pub fn at(&self, pos: isize) -> u8 {
        usize::try_from(pos)
            .ok()
            .and_then(|at| self.text.byte(at))
            .unwrap_or(0)
    }

    /// The lead byte at `pos` and the bytes its width claims (`UTF8BytesOfLead`), 0 past the end.
    fn char_bytes(&self, pos: isize) -> ([u8; 4], usize) {
        let lead = self.at(pos);
        let len = bytes_of_lead(lead);
        let mut bytes = [0u8; 4];
        bytes[0] = lead;
        for (b, slot) in bytes.iter_mut().enumerate().take(len).skip(1) {
            *slot = self.at(pos + b as isize);
        }
        (bytes, len)
    }

    /// `Document::MovePositionOutsideChar` (`:833-863`) in UTF-8.
    pub fn move_outside_char(&self, pos: isize, move_dir: isize, check_line_end: bool) -> isize {
        if pos <= 0 {
            return 0;
        }
        if pos >= self.len() {
            return self.len();
        }
        if check_line_end && self.is_crlf(pos - 1) {
            return if move_dir > 0 { pos + 1 } else { pos - 1 };
        }
        if is_trail(self.at(pos))
            && let Some((start, end)) = self.in_good_utf8(pos)
        {
            return if move_dir > 0 { end } else { start };
        }
        pos
    }

    /// `Document::IsCrLf` (`:761-767`).
    fn is_crlf(&self, pos: isize) -> bool {
        pos >= 0 && pos < self.len() - 1 && self.at(pos) == b'\r' && self.at(pos + 1) == b'\n'
    }

    /// `Document::InGoodUTF8` (`:802-829`): the character around the trail byte at `pos`.
    fn in_good_utf8(&self, pos: isize) -> Option<(isize, isize)> {
        let mut trail = pos;
        while trail > 0 && pos - trail < 4 && is_trail(self.at(trail - 1)) {
            trail -= 1;
        }
        let start = if trail > 0 { trail - 1 } else { trail };
        let width = bytes_of_lead(self.at(start));
        if width == 1 || pos - start > width as isize - 1 {
            return None;
        }
        let mut bytes = [0u8; 4];
        for (b, slot) in bytes.iter_mut().enumerate().take(width) {
            *slot = self.at(start + b as isize);
        }
        let (valid, _) = classify(&bytes[..width]);
        (valid && start + width as isize > pos).then_some((start, start + width as isize))
    }

    /// `Document::NextPosition` (`:893-933`) in UTF-8, from a character boundary.
    fn next_position(&self, pos: isize, move_dir: isize) -> isize {
        let increment = if move_dir > 0 { 1 } else { -1 };
        if pos + increment <= 0 {
            return 0;
        }
        if pos + increment >= self.len() {
            return self.len();
        }
        if increment == 1 {
            let lead = self.at(pos);
            if lead < 0x80 {
                pos + 1
            } else {
                let (bytes, len) = self.char_bytes(pos);
                let (valid, width) = classify(&bytes[..len]);
                if valid { pos + width as isize } else { pos + 1 }
            }
        } else {
            let pos = pos - 1;
            if is_trail(self.at(pos))
                && let Some((start, _)) = self.in_good_utf8(pos)
            {
                return start;
            }
            pos
        }
    }

    /// `Document::NextCharacter` (`:975-983`).
    fn next_character(&self, pos: &mut isize, move_dir: isize) -> bool {
        let next = self.next_position(*pos, move_dir);
        if next == *pos {
            return false;
        }
        *pos = next;
        true
    }

    /// `MatchesWordOptions` (`:2286-2290`) for whole word; Notepad++ never sets word start.
    fn word_options(&self, pos: isize, length: isize) -> bool {
        !self.whole_word || self.is_word_at(pos, pos + length)
    }

    /// `Document::IsWordAt` (`:2282-2284`).
    fn is_word_at(&self, start: isize, end: isize) -> bool {
        start < end && self.is_word_start_at(start) && self.is_word_end_at(end)
    }

    /// `Document::IsWordStartAt` (`:2247-2259`): the document start counts as a space before.
    fn is_word_start_at(&self, pos: isize) -> bool {
        if pos >= self.len() {
            return false;
        }
        if pos >= 0 {
            let here = self.character_after(pos);
            let before = if pos > 0 {
                self.character_before(pos)
            } else {
                u32::from(b' ')
            };
            return is_word_edge(word_class(here), word_class(before));
        }
        true
    }

    /// `Document::IsWordEndAt` (`:2265-2276`): the document end counts as a space after.
    fn is_word_end_at(&self, pos: isize) -> bool {
        if pos <= 0 {
            return false;
        }
        if pos <= self.len() {
            let after = if pos < self.len() {
                self.character_after(pos)
            } else {
                u32::from(b' ')
            };
            let before = self.character_before(pos);
            return is_word_edge(word_class(before), word_class(after));
        }
        true
    }

    /// `Document::CharacterAfter` (`:985-1000`): U+FFFD for a byte that does not start a valid
    /// character (`CharacterExtracted`, `:155-165`).
    fn character_after(&self, pos: isize) -> u32 {
        let lead = self.at(pos);
        if lead < 0x80 {
            return u32::from(lead);
        }
        let (bytes, len) = self.char_bytes(pos);
        decode(&bytes[..len]).unwrap_or(REPLACEMENT)
    }

    /// `Document::CharacterBefore` (`:1010-1035`).
    fn character_before(&self, pos: isize) -> u32 {
        let previous = self.at(pos - 1);
        if previous < 0x80 {
            return u32::from(previous);
        }
        if is_trail(previous)
            && let Some((start, end)) = self.in_good_utf8(pos - 1)
        {
            let len = (end - start) as usize;
            let mut bytes = [0u8; 4];
            for (b, slot) in bytes.iter_mut().enumerate().take(len) {
                *slot = self.at(start + b as isize);
            }
            return decode(&bytes[..len]).unwrap_or(REPLACEMENT);
        }
        REPLACEMENT
    }
}

#[inline]
fn byte_slices(before: &[u8], after: &[u8], split: isize, pos: isize) -> u8 {
    if pos < 0 {
        return 0;
    }
    let idx = pos as usize;
    if pos < split {
        before.get(idx).copied().unwrap_or(0)
    } else {
        after.get(idx - split as usize).copied().unwrap_or(0)
    }
}

#[inline]
fn char_bytes_slices(
    before: &[u8],
    after: &[u8],
    split: isize,
    pos: isize,
    lead: u8,
) -> ([u8; 4], usize) {
    let len = bytes_of_lead(lead);
    let mut bytes = [0u8; 4];
    bytes[0] = lead;
    if pos >= 0 {
        let u = pos as usize;
        if u + len <= before.len() {
            bytes[1..len].copy_from_slice(&before[u + 1..u + len]);
            return (bytes, len);
        }
        let su = split as usize;
        if u >= su && u - su + len <= after.len() {
            let a = u - su;
            bytes[1..len].copy_from_slice(&after[a + 1..a + len]);
            return (bytes, len);
        }
    }
    for (b, slot) in bytes.iter_mut().enumerate().take(len).skip(1) {
        *slot = byte_slices(before, after, split, pos + b as isize);
    }
    (bytes, len)
}

#[inline]
fn find_in_slices(
    before: &[u8],
    after: &[u8],
    from: isize,
    to: isize,
    finder: impl Fn(&[u8]) -> Option<usize>,
) -> Option<isize> {
    if from >= to {
        return None;
    }
    let start = from.max(0) as usize;
    let end = to.max(0) as usize;
    let split = before.len();
    if start < split {
        let b_end = end.min(split);
        if let Some(off) = finder(&before[start..b_end]) {
            return Some((start + off) as isize);
        }
    }
    if end > split {
        let a_start = start.saturating_sub(split);
        let a_end = (end - split).min(after.len());
        if a_start < a_end
            && let Some(off) = finder(&after[a_start..a_end])
        {
            return Some((split + a_start + off) as isize);
        }
    }
    None
}

#[inline]
fn rfind_slices_with_base(
    before: &[u8],
    after: &[u8],
    from: isize,
    to_excl: isize,
    scan: impl Fn(&[u8], isize, usize, usize) -> Option<isize>,
) -> Option<isize> {
    if from >= to_excl {
        return None;
    }
    let start = from.max(0) as usize;
    let end = to_excl.max(0) as usize;
    let split = before.len();
    if end > split {
        let a_start = start.saturating_sub(split);
        let a_end = (end - split).min(after.len());
        if a_start < a_end
            && let Some(pos) = scan(after, split as isize, a_start, a_end)
        {
            return Some(pos);
        }
    }
    if start < split {
        let b_end = end.min(split);
        if start < b_end {
            return scan(before, 0, start, b_end);
        }
    }
    None
}

#[inline]
fn rfind_in_slices(
    before: &[u8],
    after: &[u8],
    from: isize,
    to_excl: isize,
    finder: impl Fn(&[u8]) -> Option<usize>,
) -> Option<isize> {
    rfind_slices_with_base(before, after, from, to_excl, |slice, base, start, end| {
        finder(&slice[start..end]).map(|off| base + start as isize + off as isize)
    })
}

/// Materializes the up-to-`2 * (nlen - 1)` byte window straddling `before | after` once per
/// fallback search so repeated rejections (such as `whole_word`) never re-copy the boundary.
fn build_gap_bridge(
    before: &[u8],
    after: &[u8],
    split_u: usize,
    nlen: usize,
) -> Option<(usize, Vec<u8>)> {
    if before.is_empty() || after.is_empty() || nlen < 2 {
        return None;
    }
    let base = split_u.saturating_sub(nlen - 1);
    let b_part = &before[base..split_u];
    let a_len = after.len().min(nlen - 1);
    let a_part = &after[..a_len];
    if b_part.len() + a_part.len() < nlen {
        return None;
    }
    let mut buf = Vec::with_capacity(b_part.len() + a_part.len());
    buf.extend_from_slice(b_part);
    buf.extend_from_slice(a_part);
    Some((base, buf))
}

#[allow(clippy::too_many_arguments)]
fn find_needle_slices(
    finder: &memchr::memmem::Finder<'_>,
    before: &[u8],
    after: &[u8],
    split: isize,
    needle: &[u8],
    bridge: Option<(usize, &[u8])>,
    from: isize,
    end_search: isize,
    limit_pos: isize,
) -> Option<isize> {
    if from >= end_search {
        return None;
    }
    let start = from.max(0) as usize;
    let limit = (limit_pos.max(0) as usize).min(before.len() + after.len());
    let nlen = needle.len();
    let split_u = split as usize;
    if start < split_u {
        let b_end = limit.min(split_u);
        if start + nlen <= b_end
            && let Some(off) = finder.find(&before[start..b_end])
        {
            return Some((start + off) as isize);
        }
        // Check matches straddling the gap boundary (`before` -> `after`) by slicing the
        // prebuilt bridge in O(1) without per-hit allocation or re-copying.
        if let Some((base, buf)) = bridge {
            let cross_start = start.max(base);
            let cross_end = (end_search.max(0) as usize).min(split_u);
            if cross_start < cross_end {
                let win_end = (cross_end - 1 + nlen).min(limit).min(base + buf.len());
                if cross_start + nlen <= win_end
                    && let Some(off) = finder.find(&buf[cross_start - base..win_end - base])
                {
                    return Some((cross_start + off) as isize);
                }
            }
        }
    }
    if limit > split_u {
        let a_start = start.saturating_sub(split_u);
        let a_end = (limit - split_u).min(after.len());
        if a_start + nlen <= a_end
            && let Some(off) = finder.find(&after[a_start..a_end])
        {
            return Some((split_u + a_start + off) as isize);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn rfind_needle_slices(
    finder: &memchr::memmem::FinderRev<'_>,
    before: &[u8],
    after: &[u8],
    split: isize,
    needle: &[u8],
    bridge: Option<(usize, &[u8])>,
    from: isize,
    end_excl: isize,
    limit_pos: isize,
) -> Option<isize> {
    if from >= end_excl {
        return None;
    }
    let start = from.max(0) as usize;
    let stop = end_excl.max(0) as usize;
    let limit = (limit_pos.max(0) as usize).min(before.len() + after.len());
    let nlen = needle.len();
    let split_u = split as usize;
    if stop > split_u {
        let a_start = start.saturating_sub(split_u);
        let a_end = (stop - 1 + nlen)
            .min(limit)
            .saturating_sub(split_u)
            .min(after.len());
        if a_start + nlen <= a_end
            && let Some(off) = finder.rfind(&after[a_start..a_end])
        {
            return Some((split_u + a_start + off) as isize);
        }
    }
    // Check matches straddling the gap boundary (`before` -> `after`), highest start first,
    // slicing the prebuilt bridge in O(1).
    if let Some((base, buf)) = bridge {
        let cross_lo = start.max(base);
        let cross_hi = stop.min(split_u);
        if cross_lo < cross_hi {
            let win_end = (cross_hi - 1 + nlen).min(limit).min(base + buf.len());
            if cross_lo + nlen <= win_end
                && let Some(off) = finder.rfind(&buf[cross_lo - base..win_end - base])
            {
                return Some((cross_lo + off) as isize);
            }
        }
    }
    if start < split_u {
        let b_end = (stop.min(split_u) - 1 + nlen).min(limit).min(split_u);
        if start + nlen <= b_end
            && let Some(off) = finder.rfind(&before[start..b_end])
        {
            return Some((start + off) as isize);
        }
    }
    None
}

fn find_byte_slices(
    before: &[u8],
    after: &[u8],
    byte: u8,
    from: isize,
    to: isize,
) -> Option<isize> {
    find_in_slices(before, after, from, to, |slice| memchr::memchr(byte, slice))
}

fn rfind_byte_slices(
    before: &[u8],
    after: &[u8],
    byte: u8,
    from: isize,
    to_excl: isize,
) -> Option<isize> {
    rfind_in_slices(before, after, from, to_excl, |slice| {
        memchr::memrchr(byte, slice)
    })
}

fn find_ascii_ci_slices(
    before: &[u8],
    after: &[u8],
    lower: u8,
    upper: u8,
    from: isize,
    to: isize,
) -> Option<isize> {
    find_in_slices(before, after, from, to, |slice| {
        if lower == upper {
            memchr::memchr(lower, slice)
        } else {
            memchr::memchr2(lower, upper, slice)
        }
    })
}

fn rfind_ascii_ci_slices(
    before: &[u8],
    after: &[u8],
    lower: u8,
    upper: u8,
    from: isize,
    to_excl: isize,
) -> Option<isize> {
    rfind_in_slices(before, after, from, to_excl, |slice| {
        if lower == upper {
            memchr::memrchr(lower, slice)
        } else {
            memchr::memrchr2(lower, upper, slice)
        }
    })
}

fn rscan_ci_in_slice(
    slice: &[u8],
    base: isize,
    start: usize,
    end: usize,
    first_fold: u8,
    lead_mask: u128,
) -> Option<isize> {
    let upper = first_fold.to_ascii_uppercase();
    if lead_mask.count_ones() == 1 {
        let lead = 0x80 + lead_mask.trailing_zeros() as u8;
        let off = if first_fold == upper {
            memchr::memrchr2(first_fold, lead, &slice[start..end])
        } else {
            memchr::memrchr3(first_fold, upper, lead, &slice[start..end])
        };
        return off.map(|o| base + (start + o) as isize);
    }
    let mut idx = end;
    while idx > start {
        idx -= 1;
        let mut b = slice[idx];
        if b < 0x80 {
            if b.to_ascii_lowercase() == first_fold {
                return Some(base + idx as isize);
            }
            continue;
        }
        while idx > start && is_trail(b) {
            idx -= 1;
            b = slice[idx];
        }
        if !is_trail(b) && (lead_mask & (1u128 << (b - 0x80))) != 0 {
            return Some(base + idx as isize);
        }
    }
    None
}

fn rscan_ci_candidate(
    before: &[u8],
    after: &[u8],
    first_fold: u8,
    lead_mask: u128,
    from: isize,
    to_excl: isize,
) -> Option<isize> {
    rfind_slices_with_base(before, after, from, to_excl, |slice, base, start, end| {
        rscan_ci_in_slice(slice, base, start, end, first_fold, lead_mask)
    })
}

fn rscan_non_ascii_candidate(
    before: &[u8],
    after: &[u8],
    from: isize,
    to_excl: isize,
) -> Option<isize> {
    rfind_slices_with_base(before, after, from, to_excl, |slice, base, start, end| {
        let mut idx = end;
        while idx > start {
            idx -= 1;
            if slice[idx] < 0x80 {
                continue;
            }
            while idx > start && is_trail(slice[idx]) {
                idx -= 1;
            }
            return Some(base + idx as isize);
        }
        None
    })
}

/// Scans forward from `from` (up to `to`) for the next position whose lead byte could match
/// `first_fold` (`< 0x80`): either an ASCII byte folding to `first_fold`, or a UTF-8 lead byte
/// in `lead_mask` (invalid or non-matching UTF-8 bytes are skipped by their exact `classify` width).
fn scan_ci_candidate(
    before: &[u8],
    after: &[u8],
    first_fold: u8,
    lead_mask: u128,
    from: isize,
    to: isize,
) -> Option<isize> {
    if from >= to {
        return None;
    }
    let split = before.len() as isize;
    let upper = first_fold.to_ascii_uppercase();
    let single_lead =
        (lead_mask.count_ones() == 1).then(|| 0x80 + lead_mask.trailing_zeros() as u8);
    let mut pos = from;
    while pos < to {
        let (slice, base, slice_end) = if pos < split {
            (before, 0isize, to.min(split) as usize)
        } else {
            (
                after,
                split,
                (to - split).min(after.len() as isize) as usize,
            )
        };
        let mut idx = (pos - base) as usize;
        if let Some(lead) = single_lead {
            let off = if first_fold == upper {
                memchr::memchr2(first_fold, lead, &slice[idx..slice_end])
            } else {
                memchr::memchr3(first_fold, upper, lead, &slice[idx..slice_end])
            };
            if let Some(o) = off {
                return Some(base + (idx + o) as isize);
            }
            pos = base + slice_end as isize;
            continue;
        }
        while idx < slice_end {
            let b = slice[idx];
            if b < 0x80 {
                if b.to_ascii_lowercase() == first_fold {
                    return Some(base + idx as isize);
                }
                idx += 1;
            } else if (lead_mask & (1u128 << (b - 0x80))) != 0 {
                return Some(base + idx as isize);
            } else {
                let abs_pos = base + idx as isize;
                let (bytes, len) = char_bytes_slices(before, after, split, abs_pos, b);
                let (_, w) = classify(&bytes[..len]);
                idx += w;
            }
        }
        pos = base + idx as isize;
    }
    None
}

#[inline]
fn match_bytes_at(
    find: &Find<'_>,
    before: &[u8],
    after: &[u8],
    split: isize,
    pos: isize,
    needle: &[u8],
) -> bool {
    if pos >= 0 {
        let u = pos as usize;
        if u + needle.len() <= before.len() {
            return &before[u..u + needle.len()] == needle;
        }
        let su = split as usize;
        if u >= su && u - su + needle.len() <= after.len() {
            let a = u - su;
            return &after[a..a + needle.len()] == needle;
        }
    }
    (0..needle.len()).all(|i| find.at(pos + i as isize) == needle[i])
}

const REPLACEMENT: u32 = 0xFFFD;

fn is_trail(byte: u8) -> bool {
    (0x80..=0xBF).contains(&byte)
}

/// `UTF8BytesOfLead` (`UniConversion.cxx`): 1 below C2 and above F4.
fn bytes_of_lead(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 1,
    }
}

fn classify_decode(bytes: &[u8]) -> (bool, usize, u32) {
    let lead = bytes[0];
    if lead < 0x80 {
        return (true, 1, u32::from(lead));
    }
    let width = bytes_of_lead(lead);
    if width == 1 || width > bytes.len() || !is_trail(bytes[1]) {
        return (false, 1, REPLACEMENT);
    }
    match std::str::from_utf8(&bytes[..width]) {
        Ok(text) => {
            let c = u32::from(text.chars().next().unwrap_or('\0'));
            let nonchar = (c & 0xFFFE) == 0xFFFE || (0xFDD0..=0xFDEF).contains(&c);
            (!nonchar, width, c)
        }
        // A bad third or fourth byte falls through the C switch to an invalid width of 1.
        Err(_) => (false, 1, REPLACEMENT),
    }
}

/// `UTF8Classify` (`UniConversion.cxx:339-405`): whether `bytes` (as many as the lead claims)
/// are one valid character, and the width it reports. The noncharacters U+FFFE, U+FFFF, U+FDD0
/// to U+FDEF and each plane's FFFE and FFFF are invalid with their full width.
fn classify(bytes: &[u8]) -> (bool, usize) {
    let (valid, width, _) = classify_decode(bytes);
    (valid, width)
}

/// The character `bytes` encode, when `CharacterExtracted` would accept it.
fn decode(bytes: &[u8]) -> Option<u32> {
    let (valid, _, cp) = classify_decode(bytes);
    valid.then_some(cp)
}

/// `CaseFolderUnicode::Fold` of the search string (`CaseFolder.cxx:54-60`): one byte goes
/// through the ASCII table (`MakeLowerCase`, which leaves bytes above 7F alone), more through
/// the converter.
fn fold_search(search: &[u8]) -> Vec<u8> {
    if let [byte] = search {
        return vec![byte.to_ascii_lowercase()];
    }
    fold_bytes(search)
}

/// `CaseConverter::CaseConvertString` with the fold table (`CaseConvert.cxx:633-676`): each valid
/// character is replaced by its folded form when it has one; an invalid byte is copied alone.
fn fold_bytes(mixed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(mixed.len());
    let mut at = 0;
    while at < mixed.len() {
        let lead = mixed[at];
        let mut width = 1;
        let mut converted = None;
        if lead < 0x80 {
            converted = folded(u32::from(lead));
        } else {
            let len = bytes_of_lead(lead);
            let mut bytes = [0u8; 4];
            let avail = len.min(mixed.len() - at);
            bytes[..avail].copy_from_slice(&mixed[at..at + avail]);
            // An invalid character (a noncharacter too) is copied one byte at a time, so its
            // bytes come out unchanged.
            if let (true, w, cp) = classify_decode(&bytes[..len]) {
                width = w;
                converted = folded(cp);
            }
        }
        match converted {
            Some(text) => out.extend_from_slice(text.as_bytes()),
            None => out.extend_from_slice(&mixed[at..at + width]),
        }
        at += width;
    }
    out
}

/// The fold table's entry for `character` (`CaseConverter::Find`, `:625-632`).
pub(super) fn folded(character: u32) -> Option<&'static str> {
    FOLD.binary_search_by_key(&character, |&(c, _)| c)
        .ok()
        .map(|index| FOLD[index].1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharacterClass {
    Space,
    NewLine,
    Word,
    Punctuation,
}

/// The word around `caret` (`ScintillaEditView::getWordRange`, `ScintillaEditView.cpp:3891-3897`):
/// `SCI_WORDSTARTPOSITION` and `SCI_WORDENDPOSITION` with word characters only, which extend
/// over word characters each way (`Document::ExtendWordSelect`, `Document.cxx:2115-2141`). Empty
/// when neither side of the caret is a word character.
pub fn word_at(view: &str, caret: usize) -> std::ops::Range<usize> {
    let is_word = |character: char| word_class(u32::from(character)) == CharacterClass::Word;
    let start = view[..caret]
        .char_indices()
        .rev()
        .take_while(|&(_, character)| is_word(character))
        .last()
        .map_or(caret, |(at, _)| at);
    let end = view[caret..]
        .char_indices()
        .find(|&(_, character)| !is_word(character))
        .map_or(view.len(), |(at, _)| caret + at);
    start..end
}

/// `IsWordEdge` (`Document.cxx:2237-2240`).
fn is_word_edge(class: CharacterClass, next: CharacterClass) -> bool {
    class != next && matches!(class, CharacterClass::Word | CharacterClass::Punctuation)
}

/// `Document::WordCharacterClass` (`:2049-2110`) with Notepad++'s default word characters, which
/// are Scintilla's (`CharClassify::SetDefaultCharClasses`, `CharClassify.cxx:22-34`).
fn word_class(character: u32) -> CharacterClass {
    if character < 0x80 {
        return match character as u8 {
            b'\r' | b'\n' => CharacterClass::NewLine,
            0x00..=0x1F | 0x7F | b' ' => CharacterClass::Space,
            byte if byte.is_ascii_alphanumeric() || byte == b'_' => CharacterClass::Word,
            _ => CharacterClass::Punctuation,
        };
    }
    // CharacterCategory order (CharacterCategoryMap.h): Lu Ll Lt Lm Lo Mn Mc Me Nd Nl No are
    // words, Pc..So punctuation, Zs a space, Zl Zp line ends, Cc Cf Cs Co Cn spaces.
    match category(character) {
        0..=10 => CharacterClass::Word,
        11..=21 => CharacterClass::Punctuation,
        23 | 24 => CharacterClass::NewLine,
        _ => CharacterClass::Space,
    }
}

/// `CategoriseCharacter` (`CharacterCategoryMap.cxx:4193-4204`).
fn category(character: u32) -> u32 {
    if character > 0x10FFFF {
        return 29; // ccCn
    }
    let base = character * 32 + 31;
    let after = CATEGORY_RANGES.partition_point(|&value| value < base);
    CATEGORY_RANGES[after - 1] & 0x1F
}

#[cfg(test)]
mod tests {
    use super::word_at;

    #[test]
    fn word_at_extends_over_word_characters_only() {
        let view = "foo_bar, ça.x\r\n";
        assert_eq!(word_at(view, 0), 0..7, "start of a word");
        assert_eq!(word_at(view, 3), 0..7, "inside, '_' is a word character");
        assert_eq!(word_at(view, 7), 0..7, "just after it");
        assert_eq!(word_at(view, 8), 8..8, "between ',' and ' '");
        assert_eq!(word_at(view, 9), 9..12, "a two-byte letter");
        assert_eq!(word_at(view, 13), 13..14, "'.' ends the word before");
        assert_eq!(word_at(view, 15), 15..15, "inside CR LF");
        assert_eq!(word_at(view, view.len()), view.len()..view.len());
    }

    #[test]
    fn case_insensitive_search_matches_noncharacter_u_fffe() {
        let doc = "a\u{FFFE}b";
        let len = doc.len() as isize;
        let find = super::Find {
            text: super::Parts::from(doc),
            search: "\u{FFFE}".as_bytes(),
            match_case: false,
            whole_word: false,
        };
        assert_eq!(find.run(0, len), Some((1, 3)), "forward U+FFFE");
        assert_eq!(find.run(len, 0), Some((1, 3)), "reverse U+FFFE");

        let upper_find = super::Find {
            text: super::Parts::from(doc),
            search: "A\u{FFFE}B".as_bytes(),
            match_case: false,
            whole_word: false,
        };
        assert_eq!(upper_find.run(0, len), Some((0, 5)), "forward A+FFFE+B");
        assert_eq!(upper_find.run(len, 0), Some((0, 5)), "reverse A+FFFE+B");
    }

    fn backward_reference(
        find: &super::Find<'_>,
        min_pos: isize,
        max_pos: isize,
    ) -> Option<(isize, isize)> {
        let length_find = find.search.len() as isize;
        if length_find == 0 {
            return (min_pos >= 0).then_some((min_pos, 0));
        }
        let start_pos = find.move_outside_char(min_pos, -1, false);
        let end_pos = find.move_outside_char(max_pos, -1, false);
        let limit_pos = start_pos.max(end_pos);
        let mut pos = find.next_position(start_pos, -1);
        let (before_str, after_str) = find.text.slices(0..find.text.len());
        let before = before_str.as_bytes();
        let after = after_str.as_bytes();
        let split = before.len() as isize;

        if find.match_case {
            let first = find.search[0];
            while pos >= end_pos {
                let lead = find.at(pos);
                if lead == first {
                    let found = pos + length_find <= limit_pos
                        && super::match_bytes_at(find, before, after, split, pos, find.search);
                    if found && find.word_options(pos, length_find) {
                        return Some((pos, length_find));
                    }
                }
                if !find.next_character(&mut pos, -1) {
                    break;
                }
            }
            return None;
        }

        let search = super::fold_search(find.search);
        while pos >= end_pos {
            let (matched, index_document) =
                find.match_folded_at(before, after, split, pos, limit_pos, &search);
            if matched && find.word_options(pos, index_document - pos) {
                return Some((pos, index_document - pos));
            }
            if !find.next_character(&mut pos, -1) {
                break;
            }
        }
        None
    }

    fn forward_reference(
        find: &super::Find<'_>,
        min_pos: isize,
        max_pos: isize,
    ) -> Option<(isize, isize)> {
        let length_find = find.search.len() as isize;
        if length_find == 0 {
            return (min_pos >= 0).then_some((min_pos, 0));
        }
        let start_pos = find.move_outside_char(min_pos, 1, false);
        let end_pos = find.move_outside_char(max_pos, 1, false);
        let limit_pos = start_pos.max(end_pos);
        let mut pos = start_pos;
        let (before_str, after_str) = find.text.slices(0..find.text.len());
        let before = before_str.as_bytes();
        let after = after_str.as_bytes();
        let split = before.len() as isize;

        if find.match_case {
            let end_search = end_pos - length_find + 1;
            let first = find.search[0];
            if !super::is_trail(first) {
                while pos < end_search {
                    let Some(found) = super::find_byte_slices(before, after, first, pos, limit_pos)
                    else {
                        break;
                    };
                    pos = found;
                    if super::match_bytes_at(find, before, after, split, pos, find.search)
                        && find.word_options(pos, length_find)
                    {
                        return Some((pos, length_find));
                    }
                    pos += 1;
                }
                return None;
            }
            while pos < end_search {
                let lead = find.at(pos);
                if lead == first {
                    let found = pos + length_find <= limit_pos
                        && super::match_bytes_at(find, before, after, split, pos, find.search);
                    if found && find.word_options(pos, length_find) {
                        return Some((pos, length_find));
                    }
                }
                if !find.next_character(&mut pos, 1) {
                    break;
                }
            }
            return None;
        }

        let search = super::fold_search(find.search);
        while pos < end_pos {
            let (matched, index_document) =
                find.match_folded_at(before, after, split, pos, limit_pos, &search);
            if matched && find.word_options(pos, index_document - pos) {
                return Some((pos, index_document - pos));
            }
            if !find.next_character(&mut pos, 1) {
                break;
            }
        }
        None
    }

    #[test]
    fn fold_table_never_maps_to_empty() {
        assert!(super::FOLD.iter().all(|&(_, folded)| !folded.is_empty()));
    }

    #[test]
    fn exact_gap_crossing_verifies_first_byte_and_range_boundary() {
        // P1 regression: rare anchor ('!') and guard ('2') both sit after byte 0; with the gap
        // right after 'b', `match_bytes_at` must still check byte 0 ('a' != 'b').
        let mut buf = npp_regex::SearchDocument::new("b!2");
        let _ = buf.replace(1..1, "x", npp_regex::EditSource::User);
        let _ = buf.replace(1..2, "", npp_regex::EditSource::User);
        let parts = buf.parts();
        let (before, after) = parts.slices(0..parts.len());
        assert_eq!((before, after), ("b", "!2"));
        let find = super::Find {
            text: parts,
            search: b"a!2",
            match_case: true,
            whole_word: false,
        };
        assert_eq!(find.run(0, 3), None, "forward gap mismatch");
        assert_eq!(find.run(3, 0), None, "backward gap mismatch");

        // P2 regression: preserve Scintilla's forward range boundary semantics on `xab` vs `aab`.
        let xab = super::Find {
            text: super::Parts::from("xab"),
            search: b"ab",
            match_case: true,
            whole_word: false,
        };
        assert_eq!(xab.run(0, 2), Some((1, 2)), "xab in 0..2 matches 1..3");
        let aab = super::Find {
            text: super::Parts::from("aab"),
            search: b"ab",
            match_case: true,
            whole_word: false,
        };
        assert_eq!(
            aab.run(0, 2),
            None,
            "aab in 0..2 stops after failed first byte at 0"
        );

        // P3 regression: force the `FALLBACK_MISSES` (>= 64) path with `whole_word = true` over
        // a repetitive gap-spanning region in both directions, plus a valid word hit at the end.
        let needle = "a".repeat(80);
        let doc = format!("{} {} {}", "a".repeat(160), needle, "a".repeat(160));
        let split_at = 80;
        let mut fallback_buf = npp_regex::SearchDocument::new(&doc);
        let _ = fallback_buf.replace(split_at..split_at, "x", npp_regex::EditSource::User);
        let _ = fallback_buf.replace(split_at..split_at + 1, "", npp_regex::EditSource::User);
        let fb_parts = fallback_buf.parts();
        let fb_len = fb_parts.len() as isize;
        let fb_find = super::Find {
            text: fb_parts,
            search: needle.as_bytes(),
            match_case: true,
            whole_word: true,
        };
        assert_eq!(
            fb_find.run(0, fb_len),
            forward_reference(&fb_find, 0, fb_len),
            "fallback forward whole_word across gap"
        );
        assert_eq!(
            fb_find.run(fb_len, 0),
            backward_reference(&fb_find, fb_len, 0),
            "fallback backward whole_word across gap"
        );
    }

    #[test]
    fn case_insensitive_windowed_anchor_edge_cases() {
        // Needles starting with 's' or 'f' exercise `CiAnchor::Windowed` because ß/ſ/ﬁ fold to
        // leading 's'/'f'. Test overlapping hits, Unicode ligatures, and boundary anchors.
        for (doc, needle) in [
            ("xx ß_x yy", "ss_x"),
            ("xx s_s_s_ yy", "s_s_"),
            ("xx ﬁ_x yy", "fi_x"),
            ("xx İ_x yy", "i\u{0307}_x"),
            ("ſ_not_present tail s_not_present", "s_not_present"),
        ] {
            let parts = super::Parts::from(doc);
            let len = parts.len() as isize;
            let find = super::Find {
                text: parts,
                search: needle.as_bytes(),
                match_case: false,
                whole_word: false,
            };
            assert_eq!(
                find.run(0, len),
                forward_reference(&find, 0, len),
                "fwd {needle}"
            );
            assert_eq!(
                find.run(len, 0),
                backward_reference(&find, len, 0),
                "rev {needle}"
            );
        }
    }

    proptest::proptest! {
        #[test]
        fn forward_simd_matches_reference(
            doc in "[a-zA-Z0-9 _\r\n€ßKſﬁİé\u{FFFE}]{0,80}",
            split_frac in 0usize..=80,
            needle in "[a-zA-Z0-9 _€ßKſﬁİé\u{FFFE}]{1,8}",
            match_case in proptest::bool::ANY,
            whole_word in proptest::bool::ANY,
            raw_min in -2isize..90,
            raw_max in -2isize..90,
        ) {
            let split_at = doc
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(doc.len()))
                .nth(split_frac.min(doc.chars().count()))
                .unwrap_or(doc.len());
            let mut buf = npp_regex::SearchDocument::new(&doc);
            let _ = buf.replace(split_at..split_at, "x", npp_regex::EditSource::User);
            let _ = buf.replace(split_at..split_at + 1, "", npp_regex::EditSource::User);
            let parts = buf.parts();
            let len = parts.len() as isize;
            let lo = raw_min.clamp(-2, len);
            let hi = raw_max.clamp(lo.max(0), len + 2);
            let find = super::Find {
                text: parts,
                search: needle.as_bytes(),
                match_case,
                whole_word,
            };
            proptest::prop_assert_eq!(find.run(lo, hi), forward_reference(&find, lo, hi));
        }

        #[test]
        fn backward_simd_matches_reference(
            doc in "[a-zA-Z0-9 _\r\n€ßKſﬁİé\u{FFFE}]{0,80}",
            split_frac in 0usize..=80,
            needle in "[a-zA-Z0-9 _€ßKſé\u{FFFE}]{1,8}",
            match_case in proptest::bool::ANY,
            whole_word in proptest::bool::ANY,
            raw_min in -2isize..90,
            raw_max in -2isize..90,
        ) {
            let split_at = doc
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(doc.len()))
                .nth(split_frac.min(doc.chars().count()))
                .unwrap_or(doc.len());
            let mut buf = npp_regex::SearchDocument::new(&doc);
            let _ = buf.replace(split_at..split_at, "x", npp_regex::EditSource::User);
            let _ = buf.replace(split_at..split_at + 1, "", npp_regex::EditSource::User);
            let parts = buf.parts();
            if split_at > 0 && split_at < doc.len() {
                let (before, after) = parts.slices(0..parts.len());
                proptest::prop_assert!(!before.is_empty() && !after.is_empty());
            }
            let len = parts.len() as isize;
            let lo = raw_max.min(len);
            let hi = raw_min.clamp(lo + 1, (len + 2).max(lo + 1));
            let find = super::Find {
                text: parts,
                search: needle.as_bytes(),
                match_case,
                whole_word,
            };
            proptest::prop_assert_eq!(find.run(hi, lo), backward_reference(&find, hi, lo));
        }
    }

    #[test]
    fn backward_simd_matches_utf8_across_split_boundary() {
        let doc = "prefix €ßKſé suffix €ßKſé tail";
        let needle = "ßKſé";
        let split_at = doc.find('K').expect("split at multi-byte char");
        let mut buf = npp_regex::SearchDocument::new(doc);
        let _ = buf.replace(split_at..split_at, "x", npp_regex::EditSource::User);
        let _ = buf.replace(split_at..split_at + 1, "", npp_regex::EditSource::User);
        let parts = buf.parts();
        let (before, after) = parts.slices(0..parts.len());
        assert!(!before.is_empty() && !after.is_empty());

        for match_case in [true, false] {
            let find = super::Find {
                text: parts,
                search: needle.as_bytes(),
                match_case,
                whole_word: false,
            };
            let len = parts.len() as isize;
            assert_eq!(find.run(len, 0), backward_reference(&find, len, 0));
            let hit = find.run(len, 0).expect("hit");
            let first_only = find.run(hit.0, 0).expect("earlier cross-split hit");
            assert_eq!(
                first_only,
                backward_reference(&find, hit.0, 0).expect("ref earlier hit")
            );
            assert!(
                first_only.0 < split_at as isize && first_only.0 + first_only.1 > split_at as isize
            );
        }
    }
}
