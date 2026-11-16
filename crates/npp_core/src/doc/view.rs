//! The Notepad++ view of a document: the editor's LF-only text with each break's real bytes, as
//! Scintilla holds it and as search runs on it (M3 plan, "Coordinates"). [`View::apply`] turns
//! edits made in the view back into edits of the LF text and the [`Format`]'s exceptions, so
//! that `encode` of the result equals the edited view bytes.

use std::fmt;
use std::ops::Range;

use super::{EncodeError, Eol, Format};

/// A document's view text and the map between its offsets and the LF text's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    text: String,
    /// LF offsets of the breaks written as CR LF, ascending.
    two_byte: Vec<usize>,
    base: Eol,
    exceptions: Vec<(usize, Eol)>,
}

/// Edits of the LF text and the exceptions after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Ranges of the LF text before the edits, ascending and disjoint, with their new text. An
    /// edit that changes only break bytes changes no LF text and is left out.
    pub edits: Vec<(Range<usize>, String)>,
    /// `Format::exceptions` for the edited text, against the same EOL mode.
    pub exceptions: Vec<(usize, Eol)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    /// An edit is past the view, not on a character boundary, or before the previous one ends.
    BadRange(Range<usize>),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::BadRange(range) => write!(
                f,
                "view edit {range:?} is out of order or splits a character"
            ),
        }
    }
}

impl std::error::Error for ApplyError {}

/// The view of `text` in `format`: the same bytes `encode` writes in UTF-8, each `\n` with its
/// ending. The checks are `encode`'s.
pub fn view(text: &str, format: &Format) -> Result<View, EncodeError> {
    if let Some(offset) = text.find('\r') {
        return Err(EncodeError::CarriageReturn { offset });
    }
    let base = format.eol.unwrap_or(Eol::Unix);
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut two_byte = Vec::new();
    let mut exceptions = format.exceptions.iter().peekable();
    let mut start = 0;
    for (offset, _) in text.match_indices('\n') {
        out.push_str(&text[start..offset]);
        let ending = match exceptions.next_if(|&&(at, _)| at == offset) {
            Some(&(_, ending)) => ending,
            None => base,
        };
        if let Some(&&(at, _)) = exceptions.peek()
            && at <= offset
        {
            return Err(EncodeError::ExceptionNotABreak { offset: at });
        }
        if ending == Eol::Windows {
            two_byte.push(offset);
        }
        out.push_str(ending.as_str());
        start = offset + 1;
    }
    out.push_str(&text[start..]);
    if let Some(&(offset, _)) = exceptions.next() {
        return Err(EncodeError::ExceptionNotABreak { offset });
    }
    Ok(View {
        text: out,
        two_byte,
        base,
        exceptions: format.exceptions.clone(),
    })
}

impl View {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The view offset of LF offset `lf`.
    pub fn to_view(&self, lf: usize) -> usize {
        lf + self.two_byte.partition_point(|&at| at < lf)
    }

    /// The LF offset of view offset `view`. An offset between a CR and its LF maps to that
    /// break's `\n`.
    pub fn to_lf(&self, view: usize) -> usize {
        // The LF byte of the i-th two-byte break is at view offset two_byte[i] + i + 1.
        let (mut low, mut high) = (0, self.two_byte.len());
        while low < high {
            let middle = (low + high) / 2;
            if self.two_byte[middle] + middle + 1 < view {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        match self.two_byte.get(low) {
            Some(&lf) if lf + low + 1 == view => lf,
            _ => view - low,
        }
    }

    /// Turns `edits` of the view (ranges of the view before any edit, ascending and disjoint,
    /// on character boundaries, with their new text) into edits of the LF text.
    ///
    /// Each edit is widened by the CR before it and the LF after it, so that a break the edit
    /// splits or joins (CR | LF, a lone CR followed by an inserted LF, text deleted between a
    /// lone CR and an LF) lies inside it. Breaks are then read from each widened segment alone:
    /// CR LF, a lone CR and a lone LF are each one `\n`.
    pub fn apply(&self, edits: &[(Range<usize>, &str)]) -> Result<Applied, ApplyError> {
        let view = self.text.as_bytes();
        // Widened segments (view range, new view text): the edits whose widened ranges touch
        // form one segment, rebuilt from the edits' own boundaries.
        let mut segments: Vec<(Range<usize>, String)> = Vec::new();
        let mut last_end = 0;
        for (range, with) in edits {
            if range.start < last_end
                || range.start > range.end
                || range.end > view.len()
                || !self.text.is_char_boundary(range.start)
                || !self.text.is_char_boundary(range.end)
            {
                return Err(ApplyError::BadRange(range.clone()));
            }
            let start = if range.start > 0 && view[range.start - 1] == b'\r' {
                range.start - 1
            } else {
                range.start
            };
            let end = if view.get(range.end) == Some(&b'\n') {
                range.end + 1
            } else {
                range.end
            };
            match segments.last_mut() {
                Some((segment, text)) if start <= segment.end => {
                    text.push_str(&self.text[last_end..range.start]);
                    text.push_str(with);
                    segment.end = segment.end.max(end);
                }
                _ => {
                    if let Some((segment, text)) = segments.last_mut() {
                        text.push_str(&self.text[last_end..segment.end]);
                    }
                    let mut text = String::with_capacity(with.len() + 2);
                    text.push_str(&self.text[start..range.start]);
                    text.push_str(with);
                    segments.push((start..end, text));
                }
            }
            last_end = range.end;
        }
        if let Some((segment, text)) = segments.last_mut() {
            text.push_str(&self.text[last_end..segment.end]);
        }

        let mut lf_edits = Vec::with_capacity(segments.len());
        let mut exceptions = Vec::with_capacity(self.exceptions.len());
        let mut old = self.exceptions.iter().peekable();
        let mut delta: isize = 0;
        for (range, text) in &segments {
            let lf_start = self.to_lf(range.start);
            let lf_end = self.to_lf(range.end);
            while let Some(&&(at, ending)) = old.peek() {
                if at >= lf_start {
                    break;
                }
                exceptions.push(((at as isize + delta) as usize, ending));
                old.next();
            }
            while old.next_if(|&&(at, _)| at < lf_end).is_some() {}
            let old_lf = self.lf_text(range.clone());
            let (new_lf, new_breaks) = normalize(text, self.base);
            let new_start = (lf_start as isize + delta) as usize;
            exceptions.extend(
                new_breaks
                    .into_iter()
                    .map(|(at, ending)| (new_start + at, ending)),
            );
            delta += new_lf.len() as isize - (lf_end - lf_start) as isize;
            if old_lf != new_lf {
                lf_edits.push((lf_start..lf_end, new_lf));
            }
        }
        exceptions.extend(old.map(|&(at, ending)| ((at as isize + delta) as usize, ending)));
        Ok(Applied {
            edits: lf_edits,
            exceptions,
        })
    }
}

impl View {
    /// The LF text of view `range` (whose ends are not inside a CR LF), from this view's own
    /// breaks: a lone CR followed by a lone LF is two breaks here, though its bytes read back
    /// as one.
    fn lf_text(&self, range: Range<usize>) -> String {
        let mut next_pair = self
            .two_byte
            .partition_point(|&lf| lf < self.to_lf(range.start));
        let mut out = String::with_capacity(range.len());
        let mut at = range.start;
        for (offset, c) in self.text[range.clone()].char_indices() {
            let v = range.start + offset;
            if v < at {
                continue;
            }
            at = v + c.len_utf8();
            if c == '\r' {
                if self
                    .two_byte
                    .get(next_pair)
                    .is_some_and(|&lf| lf + next_pair == v)
                {
                    next_pair += 1;
                    at = v + 2;
                }
                out.push('\n');
            } else {
                out.push(c);
            }
        }
        out
    }
}

/// `segment` with each break as `\n`, and the breaks that differ from `base` at their LF
/// offsets in the result.
fn normalize(segment: &str, base: Eol) -> (String, Vec<(usize, Eol)>) {
    let mut lf = String::with_capacity(segment.len());
    let mut breaks = Vec::new();
    let mut chars = segment.chars().peekable();
    while let Some(c) = chars.next() {
        let ending = match c {
            '\r' if chars.next_if_eq(&'\n').is_some() => Eol::Windows,
            '\r' => Eol::Mac,
            '\n' => Eol::Unix,
            other => {
                lf.push(other);
                continue;
            }
        };
        if ending != base {
            breaks.push((lf.len(), ending));
        }
        lf.push('\n');
    }
    (lf, breaks)
}
