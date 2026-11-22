//! MAC-INT-1: the in-process bridge from App Intents to the editor's text operations.

use std::{panic::catch_unwind, ptr, slice, str};

use npp_core::doc::{self, Applied, Eol, Format, UniMode};
use npp_core::search::{Mode, Options, Searcher};
use npp_core::sort::{Columns, SortKind, sort_order};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextInput {
    bytes: *const u8,
    count: usize,
}

impl TextInput {
    /// The caller keeps the buffer alive and readable through the action.
    unsafe fn as_str(&self) -> Result<&str, TextError> {
        if self.count == 0 {
            return Ok("");
        }
        if self.bytes.is_null() || self.count > isize::MAX as usize {
            return Err(TextError::Input);
        }
        // SAFETY: The caller guarantees the nonempty buffer is valid for this call.
        str::from_utf8(unsafe { slice::from_raw_parts(self.bytes, self.count) })
            .map_err(|_| TextError::Input)
    }
}

#[repr(u32)]
enum TextError {
    Input = 1,
    Search = 2,
    Transform = 3,
}

#[repr(C)]
pub struct TextResult {
    bytes: *mut u8,
    count: usize,
    status: u32,
}

fn result_of(
    transform: impl FnOnce() -> Result<Vec<u8>, TextError> + std::panic::UnwindSafe,
) -> TextResult {
    match catch_unwind(transform).unwrap_or(Err(TextError::Transform)) {
        Ok(bytes) => {
            let count = bytes.len();
            let bytes = Box::into_raw(bytes.into_boxed_slice()).cast::<u8>();
            TextResult {
                bytes,
                count,
                status: 0,
            }
        }
        Err(error) => TextResult {
            bytes: ptr::null_mut(),
            count: 0,
            status: error as u32,
        },
    }
}

fn sort_lines(text: &str, descending: bool, match_case: bool) -> Result<Vec<u8>, TextError> {
    let normalized = Applied::replacing(0..0, text, &[], Eol::Unix);
    let Some((_, lf)) = normalized.edits.into_iter().next() else {
        return Err(TextError::Transform);
    };
    let lines: Vec<&str> = lf.split('\n').collect();
    let kind = if match_case {
        SortKind::Lexicographic
    } else {
        SortKind::LexicographicIgnoreCase
    };
    let order = sort_order(&lines, kind, descending, Columns::default())
        .map_err(|_| TextError::Transform)?;
    let sorted = order
        .into_iter()
        .map(|i| lines[i])
        .collect::<Vec<_>>()
        .join("\n");
    if sorted == lf {
        return Ok(text.as_bytes().to_vec());
    }
    let eol = normalized.exceptions.first().and_then(|&(offset, ending)| {
        // An exception at the first line's endpoint is the input's first separator.
        (lines[0].len() == offset).then_some(ending)
    });
    doc::encode(
        &sorted,
        &Format {
            mode: UniMode::Utf8NoBom,
            code_page: None,
            eol,
            exceptions: Vec::new(),
        },
    )
    .map_err(|_| TextError::Transform)
}

/// # Safety
/// The input points to readable bytes for the duration of this call when nonempty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_sort_lines(
    input: TextInput,
    descending: bool,
    match_case: bool,
) -> TextResult {
    result_of(|| {
        // SAFETY: The caller supplies the UTF-8 buffer for the duration of the call.
        sort_lines(unsafe { input.as_str()? }, descending, match_case)
    })
}

#[repr(C)]
pub struct ReplaceOptions {
    mode: u32,
    match_case: bool,
    whole_word: bool,
    dot_matches_newline: bool,
}

/// # Safety
/// All three inputs point to readable bytes for the duration of this call when nonempty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_replace_all_in_text(
    input: TextInput,
    query: TextInput,
    replacement: TextInput,
    options: ReplaceOptions,
) -> TextResult {
    result_of(|| {
        let mode = match options.mode {
            0 => Mode::Normal,
            1 => Mode::Extended,
            2 => Mode::Regex,
            _ => return Err(TextError::Input),
        };
        // SAFETY: The caller supplies each UTF-8 buffer for the duration of the call.
        let (input, query, replacement) =
            unsafe { (input.as_str()?, query.as_str()?, replacement.as_str()?) };
        let mut search = Searcher::new(input);
        let replaced = search
            .replace_all(
                query,
                replacement,
                &Options {
                    mode,
                    match_case: options.match_case,
                    whole_word: options.whole_word,
                    dot_matches_newline: options.dot_matches_newline,
                    wrap: true,
                    ..Options::default()
                },
                0..0,
            )
            .map_err(|_| TextError::Search)?;
        if replaced.stopped.is_some() {
            return Err(TextError::Search);
        }
        Ok(search.text().as_bytes().to_vec())
    })
}

/// # Safety
/// Pass the unchanged result of exactly one call to an action, once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_free_text_result(result: TextResult) {
    if !result.bytes.is_null() {
        // SAFETY: The caller returns the original Rust allocation and its exact extent once.
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(result.bytes, result.count)) });
    }
}
