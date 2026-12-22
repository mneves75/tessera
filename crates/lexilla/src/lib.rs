//! Notepad++'s Lexilla 5.5.5 (`upstream/lexilla`, the copy Notepad++ v8.9.9 ships, with its own
//! `LexUser` and `LexSearchResult`), behind a safe API. The portability ledger records the
//! lexer bounds corrections.
//!
//! A [`Document`] is one Lexilla lexer bound to one text, held in Tessera's port of what a lexer
//! sees of a Scintilla document (`src/document.cxx`): a style byte per text byte, Scintilla's
//! lines (LF, CR and CR LF end one), a state and a fold level per line that move with their lines
//! on edits, and the end-styled mark, so restyling after an edit starts where Scintilla's would.
//!
//! This crate answers only what Lexilla answers. Which lexer, keywords and properties a Notepad++
//! language uses, and what a style looks like, belong to `npp_core`.

use std::ffi::{CStr, CString, c_char, c_int};
use std::fmt;
use std::ops::Range;
use std::ptr::NonNull;
use std::sync::{Mutex, PoisonError};

/// The bridge's `TesseraLexilla`: a lexer and its document, opaque to Rust.
#[repr(C)]
struct Handle {
    _private: [u8; 0],
}

/// Scintilla's `Sci_Position` (`ptrdiff_t`, Sci_Position.h).
type SciPosition = isize;

unsafe extern "C" {
    fn tl_last_error() -> *const c_char;
    fn tl_lexer_count() -> c_int;
    fn tl_lexer_name(index: c_int) -> *const c_char;
    fn tl_new(
        lexer: *const c_char,
        text: *const c_char,
        len: usize,
        out: *mut *mut Handle,
    ) -> c_int;
    fn tl_free(handle: *mut Handle);
    fn tl_property_set(
        handle: *mut Handle,
        key: *const c_char,
        value: *const c_char,
        invalid: *mut SciPosition,
    ) -> c_int;
    fn tl_word_list_set(
        handle: *mut Handle,
        list: c_int,
        words: *const c_char,
        invalid: *mut SciPosition,
    ) -> c_int;
    fn tl_sub_style_bases(
        handle: *mut Handle,
        bases: *mut u8,
        capacity: usize,
        count: *mut usize,
    ) -> c_int;
    fn tl_allocate_sub_styles(
        handle: *mut Handle,
        base: c_int,
        count: c_int,
        first: *mut c_int,
    ) -> c_int;
    fn tl_set_identifiers(handle: *mut Handle, style: c_int, identifiers: *const c_char) -> c_int;
    fn tl_free_sub_styles(handle: *mut Handle) -> c_int;
    fn tl_invalidate(handle: *mut Handle, position: SciPosition);
    fn tl_colourise(handle: *mut Handle, start: SciPosition, end: SciPosition) -> c_int;
    fn tl_edit(
        handle: *mut Handle,
        position: SciPosition,
        delete_len: SciPosition,
        insertion: *const c_char,
        insertion_len: usize,
    ) -> c_int;
    fn tl_end_styled(handle: *const Handle) -> SciPosition;
    fn tl_length(handle: *const Handle) -> SciPosition;
    fn tl_text(handle: *mut Handle) -> *const c_char;
    fn tl_byte(handle: *const Handle, position: SciPosition) -> c_int;
    fn tl_lines(handle: *const Handle) -> SciPosition;
    #[cfg(test)]
    fn tl_set_line_state(handle: *mut Handle, line: SciPosition, state: c_int) -> c_int;
    #[cfg(test)]
    fn tl_set_level(handle: *mut Handle, line: SciPosition, level: c_int) -> c_int;
    #[cfg(test)]
    fn tl_fail_next_colourise(handle: *mut Handle);
    #[cfg(test)]
    fn tl_set_styles(
        handle: *mut Handle,
        start: SciPosition,
        len: SciPosition,
        styles: *const u8,
    ) -> c_int;
    fn tl_bytes(handle: *const Handle, start: SciPosition, len: SciPosition, out: *mut u8);
    fn tl_styles(
        handle: *const Handle,
        start: SciPosition,
        len: SciPosition,
        out: *mut u8,
    ) -> c_int;
    fn tl_line_start(handle: *const Handle, line: SciPosition, start: *mut SciPosition) -> c_int;
    fn tl_line_from_position(
        handle: *const Handle,
        position: SciPosition,
        line: *mut SciPosition,
    ) -> c_int;
    fn tl_fold_level(handle: *const Handle, line: SciPosition, level: *mut c_int) -> c_int;
    fn tl_line_state(handle: *const Handle, line: SciPosition, state: *mut c_int) -> c_int;
}

/// Why a call into Lexilla did not happen or did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Notepad++ creates no lexer of this name (see [`lexer_names`]).
    UnknownLexer(String),
    /// A name, key, value or word list holds a NUL byte, which ends a C string early.
    InteriorNul,
    /// A property this crate owns: `@MarkingsStruct` carries a raw pointer
    /// (LexSearchResult.cxx:116-121), and LexUser's `userDefine.udlName` and
    /// `userDefine.currentBufferID` key process-wide caches (LexUser.cxx:1282-1293).
    ReservedProperty(String),
    /// A position or range past the end of the text.
    OutOfBounds { position: usize, len: usize },
    /// A line past the last one.
    NoSuchLine(usize),
    /// A lex range boundary that is neither a line start nor the end of the text.
    NotLineBoundary(usize),
    /// A C++ exception thrown inside Lexilla or the document, with its `what()`.
    Lexilla(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnknownLexer(name) => write!(f, "Notepad++ creates no lexer named {name:?}"),
            Error::InteriorNul => f.write_str("text passed to Lexilla holds a NUL byte"),
            Error::ReservedProperty(key) => write!(f, "property {key:?} is set by this crate"),
            Error::OutOfBounds { position, len } => {
                write!(f, "position {position} is past the text's {len} bytes")
            }
            Error::NoSuchLine(line) => write!(f, "line {line} is past the last line"),
            Error::NotLineBoundary(position) => {
                write!(
                    f,
                    "position {position} is not a line start or the end of the text"
                )
            }
            Error::Lexilla(what) => write!(f, "Lexilla threw: {what}"),
        }
    }
}

impl std::error::Error for Error {}

const RESERVED_PROPERTIES: [&str; 3] = [
    "@MarkingsStruct",
    "userDefine.udlName",
    "userDefine.currentBufferID",
];

/// LexUser keeps its keyword cache and nesting state in process-wide `std::map`s
/// (`udlKeywordsMap`, `nestedMap`, `NI`; LexUser.cxx:174-213) with no lock, so its lexing runs
/// one document at a time.
static USER_LEXER: Mutex<()> = Mutex::new(());

/// LexUser's cache keys (`userDefine.udlName`, `userDefine.currentBufferID`): one per live
/// document, used for both. LexUser never removes a key's entries (LexUser.cxx:1282-1292), so a
/// dropped document's key goes back here and the next UDL document takes it: the maps hold as
/// many entries as the most UDL documents alive at once, and never shrink. Reuse is safe because
/// LexUser rebuilds both entries whenever it lexes from 0 (LexUser.cxx:818-824, 1340-1460), which
/// a user document's first lex always does; Notepad++'s keys are `Buffer` and
/// `UserLangContainer` pointers cut to `int` (ScintillaEditView.cpp:1185-1189), reused the same way.
struct UserKeys {
    issued: c_int,
    free: Vec<c_int>,
}

static USER_KEYS: Mutex<UserKeys> = Mutex::new(UserKeys {
    issued: 0,
    free: Vec::new(),
});

fn take_user_key() -> c_int {
    let mut keys = USER_KEYS.lock().unwrap_or_else(PoisonError::into_inner);
    keys.free.pop().unwrap_or_else(|| {
        // 0 is LexUser's value for an unset key.
        keys.issued += 1;
        keys.issued
    })
}

fn check(status: c_int) -> Result<(), Error> {
    if status == 0 {
        return Ok(());
    }
    // SAFETY: `tl_last_error` returns this thread's last error string, NUL-terminated and alive
    // until the next failing bridge call on this thread; it is copied at once.
    let what = unsafe { CStr::from_ptr(tl_last_error()) }
        .to_string_lossy()
        .into_owned();
    Err(Error::Lexilla(what))
}

fn c_string(text: &str) -> Result<CString, Error> {
    CString::new(text).map_err(|_| Error::InteriorNul)
}

/// `Sci_Position` from a length already bounded by an allocation, which never exceeds `isize`.
fn sci(position: usize) -> SciPosition {
    SciPosition::try_from(position).unwrap_or(SciPosition::MAX)
}

/// A non-negative `Sci_Position` the document returned.
fn unsci(position: SciPosition) -> usize {
    usize::try_from(position).unwrap_or(0)
}

/// The lexers a [`Document`] can be created with: exactly those Notepad++ v8.9.9 creates (the
/// `_lexerID` column of `ScintillaEditView::_langNameInfoArray`, ScintillaEditView.cpp:99-204).
/// Lexilla's other lexers are not compiled.
pub fn lexer_names() -> Vec<&'static str> {
    // SAFETY: no arguments; the bridge returns its catalogue's length.
    let count = unsafe { tl_lexer_count() };
    (0..count)
        .map(|index| {
            // SAFETY: `index` is below the catalogue length; the bridge returns a module's
            // `languageName`, a NUL-terminated string literal that lives as long as the program.
            let name = unsafe { CStr::from_ptr(tl_lexer_name(index)) };
            name.to_str().unwrap_or_default()
        })
        .collect()
}

/// One Lexilla lexer bound to one text, with a style byte per text byte.
///
/// The text is bytes, as in a Scintilla document. The document reports code page 65001, so lexers
/// read UTF-8; an invalid sequence reads as its lead byte alone, as in Scintilla
/// (`Document::GetCharacterAndWidth`, Document.cxx:1085-1118).
pub struct Document {
    handle: NonNull<Handle>,
    /// LexUser's cache key ([`USER_KEYS`]) for a `user` document. LexUser shares process-wide
    /// state; its lexing takes [`USER_LEXER`].
    user: Option<c_int>,
    /// A `user` document's caches are built by its first lex, which must start at 0.
    user_built: bool,
}

// SAFETY: the handle is owned by this value alone and its C++ objects have no thread affinity.
// The only state shared between documents is LexUser's, and every LexUser lex runs under
// `USER_LEXER`. `Document` is not `Sync`: `&self` methods read the document through the bridge.
unsafe impl Send for Document {}

impl Drop for Document {
    fn drop(&mut self) {
        // SAFETY: the handle came from `tl_new` and is freed exactly once, here.
        unsafe { tl_free(self.handle.as_ptr()) }
        if let Some(key) = self.user {
            USER_KEYS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .free
                .push(key);
        }
    }
}

impl Document {
    /// A document holding `text`, lexed by Lexilla's lexer `lexer` (a catalogue name such as
    /// `cpp`, `hypertext` or `user`). Nothing is styled until [`Document::colourise`] or
    /// [`Document::style_to`]; every style starts at 0.
    pub fn new(lexer: &str, text: &[u8]) -> Result<Self, Error> {
        let name = c_string(lexer)?;
        let mut handle: *mut Handle = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; `text` is valid for `text.len()` bytes and copied by
        // the document during the call; `handle` is a valid out-pointer.
        let status =
            unsafe { tl_new(name.as_ptr(), text.as_ptr().cast(), text.len(), &mut handle) };
        if status == 2 {
            return Err(Error::UnknownLexer(lexer.to_owned()));
        }
        check(status)?;
        let handle = NonNull::new(handle).ok_or_else(|| Error::Lexilla("no handle".to_owned()))?;
        let mut document = Document {
            handle,
            user: None,
            user_built: false,
        };
        if lexer == "user" {
            let key = take_user_key();
            document.user = Some(key);
            for property in ["userDefine.udlName", "userDefine.currentBufferID"] {
                document.property_set(property, &key.to_string())?;
            }
        }
        Ok(document)
    }

    fn raw(&self) -> *mut Handle {
        self.handle.as_ptr()
    }

    pub fn len(&self) -> usize {
        // SAFETY: the handle is live for `self`'s lifetime.
        unsci(unsafe { tl_length(self.raw()) })
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The whole text, contiguous. `SplitVector::BufferPointer` first moves the gap to the end, a
    /// move of everything after the last edit, so a caller that wants a byte or the length uses
    /// [`Self::byte`] or [`Self::len`].
    pub fn text(&self) -> &[u8] {
        // SAFETY: `BufferPointer` returns the document's storage with the gap moved past the
        // text, valid for `len()` bytes until the text changes, which needs `&mut self`. A
        // second call finds the gap already there and room after it, so it moves and frees
        // nothing that an earlier slice still points into.
        unsafe { std::slice::from_raw_parts(tl_text(self.raw()).cast::<u8>(), self.len()) }
    }

    /// The byte at `position`, or `None` past the end (`CellBuffer::CharAt`).
    pub fn byte(&self, position: usize) -> Option<u8> {
        // SAFETY: the handle is live for `self`'s lifetime.
        u8::try_from(unsafe { tl_byte(self.raw(), sci(position)) }).ok()
    }

    /// Scintilla's end-styled mark: every byte before it holds its current style. Scintilla moves
    /// the mark by whatever length a lexer styles (Document.cxx:2620-2650); here it is at most
    /// the end of the text.
    pub fn end_styled(&self) -> usize {
        // SAFETY: the handle is live for `self`'s lifetime.
        unsci(unsafe { tl_end_styled(self.raw()) }).min(self.len())
    }

    fn invalidate(&mut self, position: SciPosition) {
        if position >= 0 {
            // SAFETY: the handle is live; the call only lowers the end-styled mark.
            unsafe { tl_invalidate(self.raw(), position) }
        }
    }

    fn property_set(&mut self, key: &str, value: &str) -> Result<Option<usize>, Error> {
        let key = c_string(key)?;
        let value = c_string(value)?;
        let mut invalid: SciPosition = -1;
        // SAFETY: both strings are NUL-terminated and outlive the call, which copies them.
        check(unsafe { tl_property_set(self.raw(), key.as_ptr(), value.as_ptr(), &mut invalid) })?;
        self.invalidate(invalid);
        Ok((invalid >= 0).then(|| unsci(invalid)))
    }

    /// `ILexer5::PropertySet`. Returns where restyling must start, or `None` when the value
    /// changed nothing; the end-styled mark moves back there either way.
    pub fn set_property(&mut self, key: &str, value: &str) -> Result<Option<usize>, Error> {
        if RESERVED_PROPERTIES.contains(&key) {
            return Err(Error::ReservedProperty(key.to_owned()));
        }
        self.property_set(key, value)
    }

    /// `ILexer5::WordListSet` for word list `list` (0-based; LexUser's lists are
    /// `SCE_USER_KWLIST_*`, SciLexer.h). Returns where restyling must start, `None` when the list
    /// was already `words`.
    pub fn set_keywords(&mut self, list: usize, words: &str) -> Result<Option<usize>, Error> {
        let words = c_string(words)?;
        let list = c_int::try_from(list).unwrap_or(c_int::MAX);
        let mut invalid: SciPosition = -1;
        // SAFETY: `words` is NUL-terminated and outlives the call; Lexilla ignores a list index
        // it does not have (WordListSet's `n < ...` checks in each lexer).
        check(unsafe { tl_word_list_set(self.raw(), list, words.as_ptr(), &mut invalid) })?;
        self.invalidate(invalid);
        Ok((invalid >= 0).then(|| unsci(invalid)))
    }

    /// The styles that can take substyles (`ILexer5::GetSubStyleBases`).
    pub fn substyle_bases(&self) -> Result<Vec<u8>, Error> {
        let mut bases = [0u8; 256];
        let mut count = 0usize;
        // SAFETY: `bases` holds 256 bytes and the bridge copies at most that many.
        check(unsafe {
            tl_sub_style_bases(self.raw(), bases.as_mut_ptr(), bases.len(), &mut count)
        })?;
        Ok(bases[..count.min(bases.len())].to_vec())
    }

    /// `ILexer5::AllocateSubStyles`: the first of `count` new substyles of `base`, or `None` when
    /// the lexer cannot allocate them.
    pub fn allocate_substyles(&mut self, base: u8, count: u8) -> Result<Option<u8>, Error> {
        let mut first: c_int = -1;
        // SAFETY: `first` is a valid out-pointer; Lexilla checks `base` and `count` itself
        // (SubStyles.h, `Allocate` returns -1 for a style that is not a base).
        check(unsafe {
            tl_allocate_sub_styles(
                self.raw(),
                c_int::from(base),
                c_int::from(count),
                &mut first,
            )
        })?;
        Ok(u8::try_from(first).ok())
    }

    /// `ILexer5::SetIdentifiers` for substyle `style`. Everything is restyled from the start.
    pub fn set_identifiers(&mut self, style: u8, identifiers: &str) -> Result<(), Error> {
        let identifiers = c_string(identifiers)?;
        // SAFETY: `identifiers` is NUL-terminated and outlives the call; SubStyles ignores a style
        // outside its allocations (SubStyles.h, `SetIdentifiers`).
        check(unsafe { tl_set_identifiers(self.raw(), c_int::from(style), identifiers.as_ptr()) })?;
        self.invalidate(0);
        Ok(())
    }

    /// `ILexer5::FreeSubStyles`. Everything is restyled from the start.
    pub fn free_substyles(&mut self) -> Result<(), Error> {
        // SAFETY: the handle is live for `self`'s lifetime.
        check(unsafe { tl_free_sub_styles(self.raw()) })?;
        self.invalidate(0);
        Ok(())
    }

    fn check_position(&self, position: usize) -> Result<(), Error> {
        let len = self.len();
        if position > len {
            return Err(Error::OutOfBounds { position, len });
        }
        Ok(())
    }

    fn check_range(&self, range: &Range<usize>) -> Result<(), Error> {
        self.check_position(range.end)?;
        if range.start > range.end {
            return Err(Error::OutOfBounds {
                position: range.start,
                len: range.end,
            });
        }
        Ok(())
    }

    fn is_line_boundary(&self, position: usize) -> Result<bool, Error> {
        Ok(position == self.len() || self.line_start(self.line_of(position)?)? == position)
    }

    /// Lexes and folds exactly `range`, starting from the style of the byte before it, as
    /// Scintilla's `LexInterface::Colourise` does (Document.cxx:75-101).
    ///
    /// Both ends must be line starts or the end of the text, which is where Scintilla's own
    /// styling starts and stops (`EnsureStyledTo` from a line start, Document.cxx:2656; the view
    /// to the start of the line after it, `PositionAfterArea`, Editor.cxx:5364-5373). Lexers are
    /// not written for other ends: LexTOML loops forever on a range that ends inside a closing
    /// triple quote (LexTOML.cxx:290, since past its end `StyleContext` keeps `ch == chNext`,
    /// StyleContext.h:84-89).
    ///
    /// A `user` document's first call lexes from 0 whatever `range.start` is: LexUser builds its
    /// keyword caches only when it starts there (LexUser.cxx:1340), and a reused key still holds
    /// the previous document's.
    pub fn colourise(&mut self, mut range: Range<usize>) -> Result<(), Error> {
        self.check_range(&range)?;
        for position in [range.start, range.end] {
            if !self.is_line_boundary(position)? {
                return Err(Error::NotLineBoundary(position));
            }
        }
        let first_user_lex = self.user.is_some() && !self.user_built;
        if first_user_lex {
            range.start = 0;
        }
        let _user = self
            .user
            .map(|_| USER_LEXER.lock().unwrap_or_else(PoisonError::into_inner));
        // SAFETY: `0 <= start <= end <= len` was checked above, which is the range
        // the document and `ILexer5::Lex` accept.
        check(unsafe { tl_colourise(self.raw(), sci(range.start), sci(range.end)) })?;
        // LexUser builds this key's entry in a Lex from 0 (LexUser.cxx:1340), which runs only for
        // a non-empty range (tl_colourise) and may stop half way when it throws.
        if first_user_lex && range.end > 0 {
            self.user_built = true;
        }
        Ok(())
    }

    /// Styles at least up to `position` the way Scintilla's `Document::EnsureStyledTo` does
    /// (Document.cxx:2652-2666): nothing when the end-styled mark is already there, otherwise
    /// from the start of the mark's line through the line holding `position`, up to the next
    /// line start or the end of the text, as Scintilla's view asks (Editor.cxx:5364-5373).
    pub fn style_to(&mut self, position: usize) -> Result<(), Error> {
        self.check_position(position)?;
        let end_styled = self.end_styled();
        if position <= end_styled {
            return Ok(());
        }
        let next_line = self.line_of(position)? + 1;
        let end = if next_line >= self.line_count() {
            self.len()
        } else {
            self.line_start(next_line)?
        };
        let start = self.line_start(self.line_of(end_styled)?)?;
        self.colourise(start..end)
    }

    /// Replaces `range` with `insertion`. Styles, line states and fold levels before the edit are
    /// kept, the ones after it move with the text, and the end-styled mark moves back to
    /// `range.start` (Scintilla's `Document::ModifiedAt`, Document.cxx:1446-1449), or one
    /// character before it when the deletion reaches the end of the text (Document.cxx:1501-1504).
    /// It is Scintilla's delete then insert, lines and per-line data moving as CellBuffer and
    /// PerLine move them, in Scintilla's gap buffers: an edit near the last one moves little. Callers editing UTF-8 keep the range on character boundaries.
    pub fn edit(&mut self, range: Range<usize>, insertion: &[u8]) -> Result<(), Error> {
        self.check_range(&range)?;
        // SAFETY: the range is inside the text; `insertion` is valid for its length and copied
        // during the call.
        check(unsafe {
            tl_edit(
                self.raw(),
                sci(range.start),
                sci(range.end - range.start),
                insertion.as_ptr().cast(),
                insertion.len(),
            )
        })
    }

    /// The bytes in `range`, copied out with the gap left where it is.
    pub fn bytes(&self, range: Range<usize>) -> Result<Vec<u8>, Error> {
        self.check_range(&range)?;
        let mut bytes = vec![0u8; range.len()];
        // SAFETY: the range is inside the text and `bytes` holds exactly its length.
        unsafe {
            tl_bytes(
                self.raw(),
                sci(range.start),
                sci(bytes.len()),
                bytes.as_mut_ptr(),
            );
        }
        Ok(bytes)
    }

    /// The style byte of every text byte in `range`.
    pub fn styles(&self, range: Range<usize>) -> Result<Vec<u8>, Error> {
        self.check_range(&range)?;
        let mut styles = vec![0u8; range.end - range.start];
        // SAFETY: the range is inside the text and `styles` holds exactly its length.
        check(unsafe {
            tl_styles(
                self.raw(),
                sci(range.start),
                sci(styles.len()),
                styles.as_mut_ptr(),
            )
        })?;
        Ok(styles)
    }

    /// Lines in the text: one more than its line ends (LF, CR not followed by LF, CR LF), as
    /// Scintilla counts them (`Document::LinesTotal`); a text ending in a line end has an empty
    /// last line.
    pub fn line_count(&self) -> usize {
        // SAFETY: the handle is live for `self`'s lifetime.
        unsci(unsafe { tl_lines(self.raw()) })
    }

    fn check_line(&self, line: usize) -> Result<(), Error> {
        if line >= self.line_count() {
            return Err(Error::NoSuchLine(line));
        }
        Ok(())
    }

    pub fn line_start(&self, line: usize) -> Result<usize, Error> {
        self.check_line(line)?;
        let mut start: SciPosition = 0;
        // SAFETY: `line` is a line of the document; `start` is a valid out-pointer.
        check(unsafe { tl_line_start(self.raw(), sci(line), &mut start) })?;
        Ok(unsci(start))
    }

    /// The line holding byte `position` (the last line for the end of the text).
    pub fn line_of(&self, position: usize) -> Result<usize, Error> {
        self.check_position(position)?;
        let mut line: SciPosition = 0;
        // SAFETY: `position` is inside the text or at its end; `line` is a valid out-pointer.
        check(unsafe { tl_line_from_position(self.raw(), sci(position), &mut line) })?;
        Ok(unsci(line))
    }

    /// The fold level the lexer's folder gave `line` (`SC_FOLDLEVEL*` bits, Scintilla.h).
    pub fn fold_level(&self, line: usize) -> Result<i32, Error> {
        self.check_line(line)?;
        let mut level: c_int = 0;
        // SAFETY: `line` is a line of the document; `level` is a valid out-pointer.
        check(unsafe { tl_fold_level(self.raw(), sci(line), &mut level) })?;
        Ok(level)
    }

    /// The state the lexer stored for `line` (`IDocument::SetLineState`).
    pub fn line_state(&self, line: usize) -> Result<i32, Error> {
        self.check_line(line)?;
        let mut state: c_int = 0;
        // SAFETY: `line` is a line of the document; `state` is a valid out-pointer.
        check(unsafe { tl_line_state(self.raw(), sci(line), &mut state) })?;
        Ok(state)
    }

    /// Styles from `start`, as a lexer writes them; the end-styled mark stays where it was.
    #[cfg(test)]
    fn set_styles(&mut self, start: usize, styles: &[u8]) {
        // SAFETY: the handle is live; `styles` holds `styles.len()` bytes; the document drops
        // writes past the text.
        check(unsafe { tl_set_styles(self.raw(), sci(start), sci(styles.len()), styles.as_ptr()) })
            .expect("styles");
    }

    /// `IDocument::SetLineState` and `SetLevel` as a lexer calls them, for tests of how edits
    /// move per-line data.
    #[cfg(test)]
    fn set_line_data(&mut self, line: usize, state: Option<i32>, level: Option<i32>) {
        // SAFETY: the handle is live; the document bounds-checks `line` as Scintilla does.
        unsafe {
            if let Some(state) = state {
                check(tl_set_line_state(self.raw(), sci(line), state)).expect("state");
            }
            if let Some(level) = level {
                check(tl_set_level(self.raw(), sci(line), level)).expect("level");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn udl(text: &[u8], keywords: &str) -> Document {
        let mut doc = Document::new("user", text).expect("lexer");
        doc.set_keywords(7, keywords).expect("KEYWORDS1");
        doc.style_to(doc.len()).expect("lex");
        doc
    }

    fn keys_issued() -> c_int {
        USER_KEYS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .issued
    }

    /// LexUser never removes a key's map entries (LexUser.cxx:1282-1292), so a dropped
    /// document's key is handed to the next one and the maps stay as large as the most UDL
    /// documents alive at once. The only test in this binary that makes UDL documents.
    #[test]
    fn dropped_udl_documents_give_their_keys_back() {
        drop(udl(b"if x", "if"));
        let issued = keys_issued();
        for _ in 0..1_000 {
            drop(udl(b"if x", "if"));
        }
        assert_eq!(keys_issued(), issued);

        // A reused key holds the previous document's comment delimiters until LexUser rebuilds
        // its entry, which it does only when lexing from 0 (LexUser.cxx:1340-1460); a user
        // document's first lex starts there even when asked for a later line.
        let text = b"x\n// a\n# b\n";
        let commented = |comments: &str| {
            let mut doc = Document::new("user", text).expect("lexer");
            doc.set_property("userDefine.comments", comments)
                .expect("property");
            doc.colourise(2..text.len()).expect("lex");
            doc
        };
        let first = commented("00//");
        assert_eq!(
            first.styles(2..4).expect("styles"),
            [2, 2],
            "SCE_USER_STYLE_COMMENTLINE"
        );
        let key = first.user;
        drop(first);
        let second = commented("00#");
        assert_eq!(second.user, key, "the key was reused");
        assert_eq!(
            second.styles(7..8).expect("styles"),
            [2],
            "# opens a comment"
        );
        assert_ne!(second.styles(2..3).expect("styles"), [2], "// does not");

        // An empty range lexes nothing (tl_colourise), so it is not the first lex.
        let key = second.user;
        drop(second);
        let mut third = Document::new("user", text).expect("lexer");
        assert_eq!(third.user, key, "the key was reused again");
        third
            .set_property("userDefine.comments", "00//")
            .expect("property");
        third.colourise(0..0).expect("empty lex");
        third.colourise(2..text.len()).expect("lex");
        assert_eq!(
            third.styles(2..4).expect("styles"),
            [2, 2],
            "// opens a comment"
        );
        assert_ne!(third.styles(7..8).expect("styles"), [2], "# does not");

        // A first lex that fails may leave the entry half built, so the next one starts at 0 too.
        let key = third.user;
        drop(third);
        let mut fourth = Document::new("user", text).expect("lexer");
        assert_eq!(fourth.user, key, "the key was reused once more");
        fourth
            .set_property("userDefine.comments", "00#")
            .expect("property");
        // SAFETY: the handle is live.
        unsafe { tl_fail_next_colourise(fourth.raw()) };
        assert!(matches!(
            fourth.colourise(2..text.len()),
            Err(Error::Lexilla(_))
        ));
        fourth.colourise(2..text.len()).expect("lex");
        assert_eq!(
            fourth.styles(7..8).expect("styles"),
            [2],
            "# opens a comment"
        );
        assert_ne!(fourth.styles(2..3).expect("styles"), [2], "// does not");
    }

    const BASE: i32 = 0x400; // SC_FOLDLEVELBASE
    const HEADER: i32 = 0x2000; // SC_FOLDLEVELHEADERFLAG

    /// Line states and levels on every line, a lexer's view after a whole lex.
    fn with_line_data(text: &[u8], states: &[i32], levels: &[i32]) -> Document {
        let mut doc = Document::new("null", text).expect("lexer");
        for (line, &state) in states.iter().enumerate() {
            doc.set_line_data(line, Some(state), None);
        }
        for (line, &level) in levels.iter().enumerate() {
            doc.set_line_data(line, None, Some(level));
        }
        doc
    }

    fn states(doc: &Document) -> Vec<i32> {
        (0..doc.line_count())
            .map(|line| doc.line_state(line).expect("state"))
            .collect()
    }

    fn levels(doc: &Document) -> Vec<i32> {
        (0..doc.line_count())
            .map(|line| doc.fold_level(line).expect("level"))
            .collect()
    }

    /// Lines inserted inside a line copy the state of the line they are inserted at
    /// (LineState::InsertLines, PerLine.cxx:305-311): "x\ny\n" after "b" inserts line 2 with
    /// line 2's state (CellBuffer.cxx:934-937), then line 3 with line 3's, by then a copy.
    #[test]
    fn lines_inserted_mid_line_copy_the_state_after_them() {
        let mut doc = with_line_data(b"a\nb\nc\n", &[10, 11, 12, 13], &[]);
        doc.edit(3..3, b"x\ny\n").expect("edit");
        assert_eq!(doc.text(), b"a\nbx\ny\n\nc\n");
        assert_eq!(states(&doc), [10, 11, 12, 12, 12, 13]);
    }

    /// A line inserted at a line start takes its data from the line before (LineVector::
    /// InsertLine's line--, CellBuffer.cxx:208-211).
    #[test]
    fn a_line_inserted_at_a_line_start_copies_the_line_before() {
        let mut doc = with_line_data(b"a\nb\nc\n", &[10, 11, 12, 13], &[]);
        doc.edit(2..2, b"x\n").expect("edit");
        assert_eq!(states(&doc), [10, 11, 11, 12, 13]);
    }

    /// A removed line's header flag moves to the line before (LineLevels::RemoveLine,
    /// PerLine.cxx:235-246), and the line after keeps its own level.
    #[test]
    fn a_removed_line_gives_its_header_flag_to_the_line_before() {
        let mut doc = with_line_data(b"a\nb\nc\n", &[], &[BASE, BASE, BASE | HEADER, BASE + 1]);
        doc.edit(3..4, b"").expect("edit");
        assert_eq!(doc.text(), b"a\nbc\n");
        assert_eq!(levels(&doc), [BASE, BASE | HEADER, BASE + 1]);
    }

    /// Removing the line before the last leaves that line without a header flag
    /// (PerLine.cxx:241-242).
    #[test]
    fn the_last_line_loses_its_header_flag() {
        let mut doc = with_line_data(b"a\nb\n", &[], &[BASE, BASE | HEADER, BASE]);
        doc.edit(3..4, b"").expect("edit");
        assert_eq!(levels(&doc), [BASE, BASE]);
    }

    /// Never-set data reads as Scintilla's defaults and edits create none.
    #[test]
    fn unset_line_data_stays_default() {
        let mut doc = Document::new("null", b"a\nb\n").expect("lexer");
        doc.edit(1..1, b"\n\r\n").expect("edit");
        doc.edit(0..2, b"").expect("edit");
        assert_eq!(levels(&doc), vec![BASE; doc.line_count()]);
        assert_eq!(states(&doc), vec![0; doc.line_count()]);
    }

    /// The two rounds of `incremental_equals_full_relex_cpp_and_html` where LexHTML's restart
    /// differs from a restart without edits (seed 0x2545f4914f6cdd1d, rounds 25 and 51; inputs in
    /// tests/fixtures). A fresh document given the edited document's styles, line states and
    /// levels restyles exactly as it does, so no lexer-object state is involved. The one
    /// difference before the restart is the line state of the line before it, whose text the edit
    /// left alone. Each text holds a backslash before a line end inside a PHP string, and LexHTML
    /// skips that line end (`i++`, LexHTML.cxx:2569, 2596) past the `lineCurrent++` that counts
    /// lines (:1474), so every later line state is written one line early (:1465): the line before
    /// the restart holds the edited line's state, as it would in Scintilla. With that backslash
    /// replaced, the same edit restyles as a whole lex does.
    #[test]
    fn hypertext_restart_differences_come_from_a_skipped_line_end() {
        let set_up = |doc: &mut Document| {
            doc.set_keywords(0, "html head body script style div p a b")
                .expect("keywords");
            doc.set_keywords(1, "var function return if else")
                .expect("keywords");
            doc.set_keywords(4, "echo if else function class")
                .expect("keywords");
            doc.set_property("fold", "1").expect("property");
            doc.set_property("fold.html", "1").expect("property");
        };
        let lexed = |text: &[u8]| {
            let mut doc = Document::new("hypertext", text).expect("lexer");
            set_up(&mut doc);
            doc.colourise(0..doc.len()).expect("lex");
            doc
        };
        for round in [25, 51] {
            let base = format!(
                "{}/tests/fixtures/hypertext-restart-{round}",
                env!("CARGO_MANIFEST_DIR")
            );
            let read = |ext: &str| std::fs::read(format!("{base}.{ext}")).expect("fixture");
            let range: Vec<usize> = String::from_utf8(read("range"))
                .expect("ASCII")
                .split_whitespace()
                .map(|n| n.parse().expect("number"))
                .collect();
            let before = read("before");
            let mut doc = lexed(&before);
            doc.edit(range[0]..range[1], &read("insert")).expect("edit");
            let restart_line = doc.line_of(doc.end_styled()).expect("line");
            let restart = doc.line_start(restart_line).expect("line start");
            let styles = doc.styles(0..doc.len()).expect("styles");
            let lines = doc.line_count();
            let states: Vec<i32> = (0..lines)
                .map(|l| doc.line_state(l).expect("state"))
                .collect();
            let levels: Vec<i32> = (0..lines)
                .map(|l| doc.fold_level(l).expect("level"))
                .collect();
            doc.style_to(doc.len()).expect("restyle");
            let incremental = doc.styles(0..doc.len()).expect("styles");

            let mut seeded = Document::new("hypertext", doc.text()).expect("lexer");
            set_up(&mut seeded);
            seeded.set_styles(0, &styles);
            for line in 0..lines {
                seeded.set_line_data(line, Some(states[line]), Some(levels[line]));
            }
            seeded.colourise(restart..seeded.len()).expect("restart");
            assert_eq!(seeded.styles(0..seeded.len()).expect("styles"), incremental);

            let mut whole = lexed(doc.text());
            let whole_states: Vec<i32> = (0..lines)
                .map(|l| whole.line_state(l).expect("state"))
                .collect();
            let stale: Vec<usize> = (0..restart_line)
                .filter(|&l| states[l] != whole_states[l])
                .collect();
            assert_eq!(stale, [restart_line - 1], "round {round}");
            assert!(range[0] >= doc.line_start(restart_line).expect("start"));
            assert_eq!(
                styles[..restart],
                whole.styles(0..restart).expect("styles")[..]
            );
            let whole_styles = whole.styles(0..whole.len()).expect("styles");
            whole.colourise(restart..whole.len()).expect("restart");
            assert_eq!(whole.styles(0..whole.len()).expect("styles"), whole_styles);
            assert_ne!(incremental, whole_styles, "round {round} still differs");

            // SCE_HPHP_HSTRING and SCE_HPHP_SIMPLESTRING.
            let lexed_before = lexed(&before);
            let in_php_string: Vec<usize> = (0..before.len() - 1)
                .filter(|&i| before[i] == b'\\' && before[i + 1] == b'\n')
                .filter(|&i| [119, 120].contains(&lexed_before.styles(i..i + 1).expect("style")[0]))
                .collect();
            assert_eq!(in_php_string.len(), 1, "round {round}");
            let mut plain = before.clone();
            plain[in_php_string[0]] = b'x';
            let mut doc = lexed(&plain);
            doc.edit(range[0]..range[1], &read("insert")).expect("edit");
            doc.style_to(doc.len()).expect("restyle");
            let whole = lexed(doc.text());
            assert_eq!(
                doc.styles(0..doc.len()).expect("styles"),
                whole.styles(0..whole.len()).expect("styles"),
                "round {round} without the skipped line end"
            );
        }
    }
}
