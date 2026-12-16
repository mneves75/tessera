//! Notepad++'s regular-expression search: its Boost wrapper (`boostregex/BoostRegExSearch.cxx`,
//! v8.9.9 with Tessera's bounded-substitution and thread-local patches) with the Boost.Regex
//! 1.92 headers it ships and Scintilla's `UniConversion`, compiled from `upstream/` against the
//! stand-in `Document` in `standin/` (ADR 0013).
//!
//! A [`SearchDocument`] is one Scintilla document as the wrapper sees it: UTF-8 text, the
//! wrapper's state (the last match, which decides whether a zero-length match may repeat,
//! `BoostRegExSearch.cxx:296-330`, and which [`SearchDocument::format_all`] formats) and the
//! watcher that edits notify. Keep one per buffer and report every edit through
//! [`SearchDocument::replace`].
//!
//! The text is always valid UTF-8, as Tessera's buffers are. Upstream's `UTF8DocumentIterator`
//! misreads invalid bytes: a 0xFE or 0xFF lead indexes past `m_firstByteMask`
//! (`UTF8DocumentIterator.cxx:130-139`), and stepping back skips a stray trail byte that stepping
//! forward counted as a character (`:113-115`), which can end a match before its start.
//! The noncharacters, which `UTF8Classify` also calls invalid, are whole characters in the
//! bridge (ADR 0013), so every iterator start is a character boundary.
//!
//! This crate is the regex half of `Document::FindText` only. Normal and Extended searches, and
//! the flags each Notepad++ operation adds (`FindReplaceDlg.cpp:3063-3087`, `:3540-3545`), belong
//! to `npp_core::search`.

use std::ffi::{CString, c_char, c_int};
use std::ops::Range;

#[repr(C)]
struct Handle {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn npp_regex_new(bytes: *const c_char, len: usize) -> *mut Handle;
    fn npp_regex_free(handle: *mut Handle);
    fn npp_regex_text(handle: *mut Handle, len: *mut usize) -> *const c_char;
    fn npp_regex_parts(
        handle: *mut Handle,
        before: *mut *const c_char,
        before_len: *mut usize,
        after: *mut *const c_char,
        after_len: *mut usize,
    );
    fn npp_regex_message(handle: *const Handle, len: *mut usize) -> *const c_char;
    fn npp_regex_replace(
        handle: *mut Handle,
        position: isize,
        delete_length: isize,
        insertion: *const c_char,
        insertion_length: usize,
        source: c_int,
    );
    fn npp_regex_find(
        handle: *mut Handle,
        pattern: *const c_char,
        min_pos: isize,
        max_pos: isize,
        flags: c_int,
        length: *mut isize,
    ) -> isize;
    fn npp_regex_format(
        handle: *mut Handle,
        format: *const c_char,
        out: *mut *const c_char,
        out_length: *mut usize,
    ) -> bool;
    fn npp_regex_format_bounded(
        handle: *mut Handle,
        format: *const c_char,
        max_bytes: usize,
        out: *mut *const c_char,
        out_length: *mut usize,
    ) -> c_int;
}

// Scintilla's SCFIND_* values (ScintillaTypes.h:287-295) and Notepad++'s additions
// (scintilla/include/BoostRegexSearch.h:4-10).
const SCFIND_WHOLEWORD: u32 = 0x2;
const SCFIND_MATCHCASE: u32 = 0x4;
const SCFIND_REGEXP: u32 = 0x0020_0000;
const SCFIND_POSIX: u32 = 0x0040_0000;
const SCFIND_REGEXP_DOTMATCHESNL: u32 = 0x1000_0000;
const SCFIND_REGEXP_EMPTYMATCH_NOTAFTERMATCH: u32 = 0x2000_0000;
const SCFIND_REGEXP_EMPTYMATCH_ALL: u32 = 0x4000_0000;
const SCFIND_REGEXP_EMPTYMATCH_ALLOWATSTART: u32 = 0x8000_0000;
const SCFIND_REGEXP_SKIPCRLFASONE: u32 = 0x0800_0000;

/// Which zero-length matches the wrapper accepts (`SCFIND_REGEXP_EMPTYMATCH_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptyMatch {
    /// `EMPTYMATCH_NONE`: never.
    #[default]
    None,
    /// `EMPTYMATCH_NOTAFTERMATCH`: not at the start of a search that continues the last match.
    NotAfterMatch,
    /// `EMPTYMATCH_ALL`: also there, unless the last match was itself empty.
    All,
}

/// The search flags of a regex search, as Notepad++ sets them with `SCI_SETSEARCHFLAGS`.
/// `SCFIND_REGEXP | SCFIND_POSIX` is always on (`Searching::buildSearchFlags`,
/// `FindReplaceDlg.h:124-129`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindFlags {
    /// `SCFIND_MATCHCASE`; off compiles the pattern with `icase`.
    pub match_case: bool,
    /// `SCFIND_WHOLEWORD`. Passed through as Notepad++ passes it; the wrapper ignores it
    /// (`BoostRegexSearch::FindText`'s unnamed `word` parameter).
    pub whole_word: bool,
    /// `SCFIND_REGEXP_DOTMATCHESNL`; off searches with `match_not_dot_newline`.
    pub dot_matches_newline: bool,
    pub empty_match: EmptyMatch,
    /// `SCFIND_REGEXP_EMPTYMATCH_ALLOWATSTART`.
    pub allow_empty_at_start: bool,
    /// `SCFIND_REGEXP_SKIPCRLFASONE`: after a rejected empty match, step over CR LF as one.
    pub skip_crlf_as_one: bool,
}

impl FindFlags {
    /// The `SCI_SETSEARCHFLAGS` word.
    pub fn bits(self) -> u32 {
        let mut bits = SCFIND_REGEXP | SCFIND_POSIX;
        for (on, bit) in [
            (self.match_case, SCFIND_MATCHCASE),
            (self.whole_word, SCFIND_WHOLEWORD),
            (self.dot_matches_newline, SCFIND_REGEXP_DOTMATCHESNL),
            (
                self.empty_match == EmptyMatch::NotAfterMatch,
                SCFIND_REGEXP_EMPTYMATCH_NOTAFTERMATCH,
            ),
            (
                self.empty_match == EmptyMatch::All,
                SCFIND_REGEXP_EMPTYMATCH_ALL,
            ),
            (
                self.allow_empty_at_start,
                SCFIND_REGEXP_EMPTYMATCH_ALLOWATSTART,
            ),
            (self.skip_crlf_as_one, SCFIND_REGEXP_SKIPCRLFASONE),
        ] {
            if on {
                bits |= bit;
            }
        }
        bits
    }
}

/// Who made an edit: the wrapper keeps continuing after a user edit that replaces the last match,
/// never after an undo or redo (`BoostRegExSearch.cxx:144-167`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditSource {
    User,
    Undo,
    Redo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The wrapper's −2 (`FIND_INVALID_REGULAR_EXPRESSION`): Boost's `regex_error` text, which
    /// Notepad++ shows as the status tooltip.
    InvalidRegex(String),
    /// The wrapper's −3, or an exception the bridge caught: the search gave up (Boost's
    /// complexity limit among them) with this text.
    Search(String),
    /// Boost's formatter threw (for example because no search has matched yet), or the
    /// replacement holds a `\x{…}` escape this crate refuses ([`SearchDocument::format_all`]).
    Format(String),
    /// The pattern or replacement holds a NUL byte, which the wrapper's `const char *` cannot
    /// carry.
    Nul,
    /// A position beyond the document, a range whose start is after its end, or an edit that
    /// does not start and end on character boundaries.
    OutOfBounds,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRegex(text) => write!(f, "invalid regular expression: {text}"),
            Self::Search(text) => write!(f, "search failed: {text}"),
            Self::Format(text) => write!(f, "replacement failed: {text}"),
            Self::Nul => f.write_str("NUL byte in pattern or replacement"),
            Self::OutOfBounds => f.write_str("position outside the document"),
        }
    }
}

impl std::error::Error for Error {}

/// Result of [`SearchDocument::format_all_up_to`] when an output byte cap applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoundedFormatError {
    Limit(usize),
    Format(Error),
}

impl From<Error> for BoundedFormatError {
    fn from(error: Error) -> Self {
        Self::Format(error)
    }
}

/// A document's text as the two sides of Scintilla's gap buffer (`SplitVector.h`), each valid
/// UTF-8. Offsets are offsets of the whole text.
#[derive(Clone, Copy, Debug)]
pub struct Parts<'a> {
    before: &'a str,
    after: &'a str,
}

/// A text in one piece.
impl<'a> From<&'a str> for Parts<'a> {
    fn from(text: &'a str) -> Self {
        Parts {
            before: text,
            after: "",
        }
    }
}

impl<'a> Parts<'a> {
    pub fn len(&self) -> usize {
        self.before.len() + self.after.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The byte at `at`, or `None` past the end.
    pub fn byte(&self, at: usize) -> Option<u8> {
        match at.checked_sub(self.before.len()) {
            None => Some(self.before.as_bytes()[at]),
            Some(after) => self.after.as_bytes().get(after).copied(),
        }
    }

    /// As `str::is_char_boundary` over the whole text.
    pub fn is_char_boundary(&self, at: usize) -> bool {
        match at.checked_sub(self.before.len()) {
            None => self.before.is_char_boundary(at),
            Some(after) => self.after.is_char_boundary(after),
        }
    }

    /// `range` of the text as its piece before the gap and its piece after it. Panics as
    /// slicing a `str` does.
    pub fn slices(&self, range: Range<usize>) -> (&'a str, &'a str) {
        let split = self.before.len();
        let before = &self.before[range.start.min(split)..range.end.min(split)];
        let after = &self.after[range.start.saturating_sub(split)..range.end.saturating_sub(split)];
        (before, after)
    }

    /// Appends `range` of the text to `out`.
    pub fn push_to(&self, range: Range<usize>, out: &mut String) {
        let (before, after) = self.slices(range);
        out.push_str(before);
        out.push_str(after);
    }
}

/// One UTF-8 document with Notepad++'s regex searcher attached.
pub struct SearchDocument {
    handle: *mut Handle,
}

// SAFETY: the handle is owned by this value and only reached through it; mutation takes
// `&mut self`. A find's error message, `g_exceptionMessage`, is `thread_local` in the vendored
// BoostRegExSearch.cxx, so it is the calling thread's own. The process-wide state Boost keeps
// (the object and memory-block caches, the traits' message catalog) is guarded inside Boost,
// which build.rs selects with `BOOST_HAS_THREADS`. Formatting reads only this handle's match and regex.
unsafe impl Send for SearchDocument {}

impl SearchDocument {
    pub fn new(text: &str) -> Self {
        // SAFETY: `text` is valid for `text.len()` bytes; the bridge copies it.
        let handle = unsafe { npp_regex_new(text.as_ptr().cast(), text.len()) };
        assert!(!handle.is_null(), "npp_regex: allocation failed");
        Self { handle }
    }

    /// The text in one piece. Scintilla's gap buffer moves its gap to the end for this
    /// (`CellBuffer::BufferPointer`), which costs the text after the gap: in a loop, read
    /// through [`SearchDocument::parts`] instead.
    pub fn text(&mut self) -> &str {
        let mut len = 0;
        // SAFETY: the bytes are the document's own buffer, unchanged until the next `&mut self`
        // call, which the borrow of `self` excludes. They are valid UTF-8: `new` and `replace`
        // only ever put whole `&str` text in at character boundaries.
        unsafe {
            // An allocation failure aborts inside the bridge (bridge/npp_regex.cpp, top).
            let data = npp_regex_text(self.handle, &mut len);
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(data.cast(), len))
        }
    }

    /// The text on each side of the gap, without moving it.
    pub fn parts(&self) -> Parts<'_> {
        let (mut before, mut before_len, mut after, mut after_len) =
            (std::ptr::null(), 0, std::ptr::null(), 0);
        // SAFETY: `npp_regex_parts` only reads the buffer's layout (it moves no bytes). The
        // pointers are valid for their lengths until the next `&mut self` call, which the borrow
        // of `self` excludes; an empty side is not read. Each side is valid UTF-8 because the
        // gap only ever sits where an edit put it, at a character boundary (`replace` checks),
        // or at an end.
        unsafe {
            npp_regex_parts(
                self.handle,
                &mut before,
                &mut before_len,
                &mut after,
                &mut after_len,
            );
            let side = |data: *const c_char, len: usize| {
                if len == 0 {
                    ""
                } else {
                    std::str::from_utf8_unchecked(std::slice::from_raw_parts(data.cast(), len))
                }
            };
            Parts {
                before: side(before, before_len),
                after: side(after, after_len),
            }
        }
    }

    /// Replaces `range` with `with`, as `SCI_REPLACETARGET` does (a delete, then an insert), and
    /// notifies the wrapper's watcher. Both ends must be character boundaries.
    pub fn replace(
        &mut self,
        range: Range<usize>,
        with: &str,
        source: EditSource,
    ) -> Result<(), Error> {
        let text = self.parts();
        if range.start > range.end
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            return Err(Error::OutOfBounds);
        }
        let source = match source {
            EditSource::User => 0,
            EditSource::Undo => 1,
            EditSource::Redo => 2,
        };
        // SAFETY: the range is inside the document (checked above, and a slice length fits
        // `isize`); `with` is valid for `with.len()` bytes and copied during the call.
        // An allocation failure aborts the process inside the bridge, never leaving a broken
        // gap buffer behind (bridge/npp_regex.cpp, top).
        unsafe {
            npp_regex_replace(
                self.handle,
                range.start as isize,
                (range.end - range.start) as isize,
                with.as_ptr().cast(),
                with.len(),
                source,
            )
        }
        Ok(())
    }

    /// `SCI_SEARCHINTARGET` over the target `from`..`to` with `pattern` and `flags`: forward when
    /// `from <= to`, backward when `from > to`. The match is a byte range of the document.
    ///
    /// As in `Document::FindText` (`Document.cxx:2354-2355`), an empty pattern matches at `from`
    /// without running the engine (and so finds nothing from a negative `from`).
    ///
    /// The positions are signed because Notepad++ sends them so: an upward Find from position 0
    /// targets −1..0 (`FindReplaceDlg.cpp:3029-3033`). The wrapper moves negative positions to 0
    /// (`MovePositionOutsideChar`) but reads the raw start for its continuation rule
    /// (`BoostRegExSearch.cxx:322-325`).
    pub fn find(
        &mut self,
        pattern: &str,
        from: isize,
        to: isize,
        flags: FindFlags,
    ) -> Result<Option<Range<usize>>, Error> {
        let len = self.parts().len();
        if from > len as isize || to > len as isize {
            return Err(Error::OutOfBounds);
        }
        let pattern = CString::new(pattern).map_err(|_| Error::Nul)?;
        if pattern.as_bytes().is_empty() {
            // Document.cxx:2354-2355 returns `from` itself, which below 0 reads as "not found".
            return Ok(usize::try_from(from).ok().map(|at| at..at));
        }
        let mut length = pattern.as_bytes().len() as isize;
        // SAFETY: `pattern` is NUL-terminated and outlives the call; `length` is a valid out
        // parameter; both positions are at most the document length, and the C++ side moves
        // negative ones to 0 (MovePositionOutsideChar).
        let position = unsafe {
            npp_regex_find(
                self.handle,
                pattern.as_ptr(),
                from,
                to,
                flags.bits() as c_int,
                &mut length,
            )
        };
        match position {
            -1 => Ok(None),
            -2 => Err(Error::InvalidRegex(self.message())),
            p if p < 0 => Err(Error::Search(self.message())),
            // The wrapper's range is `[pos(), pos() + length]` of two iterators; it cannot leave
            // the document on valid UTF-8, but nothing past this point should trust that.
            p if length < 0 || (p + length) as usize > len => Err(Error::Search(format!(
                "the engine returned {p}+{length} in a document of {len} bytes"
            ))),
            p => Ok(Some(p as usize..(p + length) as usize)),
        }
    }

    /// `SCI_REPLACETARGETRE`'s substitution: Boost's `match_results::format` with `format_all`
    /// over the last match (`BoostRegExSearch.cxx:466-478`). The wrapper measures the result with
    /// `strlen`, so it ends at its first NUL.
    ///
    /// Refused here, never formatted: a `\x{…}` escape that Boost would put as a unit above FFFF
    /// (see `wide_hex_escape`). Boost puts the value as one `wchar_t` (`regex_format.hpp:536-558`),
    /// which is 32 bits on macOS, and Scintilla's `UTF8Length` counts 3 bytes for a unit above
    /// FFFF where `UTF8AppendCharacter` writes 4 (`UniConversion.cxx:66-103`): `wcharToUtf8`'s
    /// buffer would overflow. On Windows the value is cut to 16 bits instead. The check cannot sit
    /// on the formatted string: `SubstituteByPosition` formats and converts in one call.
    ///
    /// Only a match the regex engine returned on the text as it is now can be formatted: before
    /// any match, after any edit, and after an empty search, formatting fails until the engine
    /// matches again (Boost's match keeps iterators at the old positions).
    ///
    /// With every unit at most FFFF the result is UTF-8: `UTF8FromUTF16` reads any surrogate as
    /// the lead of a pair with the unit after it (`UniConversion.cxx:117-131`).
    pub fn format_all(&mut self, format: &str) -> Result<String, Error> {
        if let Some(escape) = wide_hex_escape(format) {
            return Err(Error::Format(format!(
                "{escape} is not a UTF-16 unit (hex digits up to FFFF)"
            )));
        }
        let format = CString::new(format).map_err(|_| Error::Nul)?;
        let mut out = std::ptr::null();
        let mut out_length = 0;
        // SAFETY: `format` is NUL-terminated and outlives the call; on success `out` points at
        // `out_length` bytes owned by the handle, copied before the next call.
        unsafe {
            if npp_regex_format(self.handle, format.as_ptr(), &mut out, &mut out_length) {
                let bytes = std::slice::from_raw_parts(out.cast(), out_length).to_vec();
                String::from_utf8(bytes).map_err(|_| {
                    Error::Format("the formatter wrote bytes that are not UTF-8".into())
                })
            } else {
                Err(Error::Format(self.message()))
            }
        }
    }

    /// Bounded variant of [`Self::format_all`] that aborts inside Boost's output iterator as soon
    /// as UTF-8 output would exceed `max_bytes`.
    pub fn format_all_up_to(
        &mut self,
        format: &str,
        max_bytes: usize,
    ) -> Result<String, BoundedFormatError> {
        if let Some(escape) = wide_hex_escape(format) {
            return Err(BoundedFormatError::Format(Error::Format(format!(
                "{escape} is not a UTF-16 unit (hex digits up to FFFF)"
            ))));
        }
        let format = CString::new(format).map_err(|_| BoundedFormatError::Format(Error::Nul))?;
        let mut out = std::ptr::null();
        let mut out_length = 0;
        // SAFETY: `format` is NUL-terminated and outlives the call; on status == 1 `out` points at
        // `out_length` bytes owned by the handle, copied before the next call.
        unsafe {
            match npp_regex_format_bounded(
                self.handle,
                format.as_ptr(),
                max_bytes,
                &mut out,
                &mut out_length,
            ) {
                1 => {
                    let bytes = std::slice::from_raw_parts(out.cast(), out_length).to_vec();
                    String::from_utf8(bytes).map_err(|_| {
                        BoundedFormatError::Format(Error::Format(
                            "the formatter wrote bytes that are not UTF-8".into(),
                        ))
                    })
                }
                -2 => Err(BoundedFormatError::Limit(max_bytes)),
                _ => Err(BoundedFormatError::Format(Error::Format(self.message()))),
            }
        }
    }

    fn message(&self) -> String {
        let mut len = 0;
        // SAFETY: the handle's own message string, copied before any other call.
        let bytes = unsafe {
            let data = npp_regex_message(self.handle, &mut len);
            std::slice::from_raw_parts(data.cast::<u8>(), len)
        };
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// The first `\x{…}` escape that Boost's `format_all` would put as a unit above FFFF, as written
/// in `format`. The scan follows `basic_regex_formatter` (`regex_format.hpp`): a backslash starts
/// an escape (`:222-224`) that consumes the next character, `\c` one more (`:574-582`), and
/// `\x{` reads hex digits with `trivial_format_traits` (`:69-71`, the default for
/// `match_results::format`, `:1080`): `global_toi` over `global_value`
/// (`regex_traits_defaults.hpp:897-935`), -1 on overflow, cast to `int`. A value that is negative
/// or not closed by `}` is put literally (`:540-555`). Nothing else is skipped: `$` forms and
/// `$+{…}` names are scanned like plain text, which can only refuse more, never less (a skip
/// would have to model `format_perl` exactly, `$$+{\x{1F600}}` being an escape after a `$$`).
fn wide_hex_escape(format: &str) -> Option<&str> {
    let bytes = format.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => match bytes.get(i + 1) {
                None => return None,
                Some(b'x') if bytes.get(i + 2) == Some(&b'{') => {
                    let digits = bytes[i + 3..]
                        .iter()
                        .take_while(|byte| byte.is_ascii_hexdigit())
                        .count();
                    // global_toi: -1 once the value passes intmax_t's max / 16.
                    let mut value: i64 = 0;
                    let mut overflow = digits == 0;
                    for &byte in &bytes[i + 3..i + 3 + digits] {
                        let digit = i64::from((byte as char).to_digit(16).unwrap_or(0));
                        value = value * 16 + digit;
                        if value > i64::MAX / 16 {
                            overflow = true;
                            break;
                        }
                    }
                    let unit = value as i32;
                    let closed = bytes.get(i + 3 + digits) == Some(&b'}');
                    if overflow || unit < 0 {
                        i += 3;
                    } else if !closed {
                        i += 2;
                    } else if unit > 0xFFFF {
                        return Some(&format[i..i + 3 + digits + 1]);
                    } else {
                        i += 3 + digits + 1;
                    }
                }
                Some(b'c') => i += 3,
                Some(_) => i += 2,
            },
            _ => i += 1,
        }
    }
    None
}

impl Drop for SearchDocument {
    fn drop(&mut self) {
        // SAFETY: the handle came from `npp_regex_new` and is freed exactly once, here.
        unsafe { npp_regex_free(self.handle) }
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn backward_regex_find_preserves_match_for_format_all() {
        let mut doc = SearchDocument::new("foo1 foo2");
        let found = doc
            .find(r"foo(\d)", 9, 0, FindFlags::default())
            .expect("backward search");
        assert_eq!(found, Some(5..9));
        assert_eq!(doc.format_all("$1").as_deref(), Ok("2"));
    }

    #[test]
    fn format_all_up_to_preserves_embedded_nul_bytes_in_captures() {
        let mut doc = SearchDocument::new("a\0b");
        let found = doc
            .find(r"(a.b)", 0, 3, FindFlags::default())
            .expect("search");
        assert_eq!(found, Some(0..3));
        assert_eq!(doc.format_all_up_to("$1", 64).as_deref(), Ok("a\0b"));

        let mut nul_pair = SearchDocument::new("\0\0");
        let found_nuls = nul_pair
            .find(r"(..)", 0, 2, FindFlags::default())
            .expect("search");
        assert_eq!(found_nuls, Some(0..2));
        assert_eq!(nul_pair.format_all_up_to("$1", 64).as_deref(), Ok("\0\0"));
    }
}
