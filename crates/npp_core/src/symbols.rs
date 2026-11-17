//! View › Show Symbol: the mark Scintilla draws at each line break (docs/spec/06-commands.md,
//! VIEW-SYM-1).

use crate::doc::Eol;

/// Every break of `text` (Tessera's LF text, one `\n` per break) with its own ending: the one in
/// `exceptions` (`Format::exceptions`, ascending by offset) where there is one, else `mode`
/// (`Format::eol`; Unix when the document had no break). Scintilla draws the bytes each line
/// really ends with (`SCI_SETVIEWEOL`, `ScintillaEditView.h:428-430`), not the document's mode.
pub fn eol_marks(text: &str, mode: Option<Eol>, exceptions: &[(usize, Eol)]) -> Vec<(usize, Eol)> {
    let mode = mode.unwrap_or(Eol::Unix);
    let mut exceptions = exceptions.iter().peekable();
    text.match_indices('\n')
        .map(|(offset, _)| {
            while exceptions.next_if(|&&(at, _)| at < offset).is_some() {}
            let ending = match exceptions.next_if(|&&(at, _)| at == offset) {
                Some(&(_, ending)) => ending,
                None => mode,
            };
            (offset, ending)
        })
        .collect()
}

/// The mark's text: the names of the control characters a break holds, as Scintilla's
/// representations name them (`scintilla/src/PositionCache.cxx:713`): CR, LF, or both.
pub fn eol_label(eol: Eol) -> &'static str {
    match eol {
        Eol::Windows => "CRLF",
        Eol::Mac => "CR",
        Eol::Unix => "LF",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_break_takes_its_exception_or_the_mode() {
        // "a\r\nb\nc\rd" as M1 holds it: LF text, mode CRLF, two exceptions.
        let text = "a\nb\nc\nd";
        let marks = eol_marks(text, Some(Eol::Windows), &[(3, Eol::Unix), (5, Eol::Mac)]);
        assert_eq!(marks, [(1, Eol::Windows), (3, Eol::Unix), (5, Eol::Mac)]);
        let labels: Vec<_> = marks.iter().map(|&(_, eol)| eol_label(eol)).collect();
        assert_eq!(labels, ["CRLF", "LF", "CR"]);
    }

    #[test]
    fn no_break_no_mark_and_no_mode_is_unix() {
        assert!(eol_marks("abc", Some(Eol::Windows), &[]).is_empty());
        assert_eq!(eol_marks("a\n", None, &[]), [(1, Eol::Unix)]);
    }

    #[test]
    fn a_stale_exception_off_any_break_is_skipped() {
        // An exception whose offset is no longer a break does not shift the ones after it.
        assert_eq!(
            eol_marks(
                "ab\nc\n",
                Some(Eol::Unix),
                &[(1, Eol::Mac), (4, Eol::Windows)]
            ),
            [(2, Eol::Unix), (4, Eol::Windows)]
        );
    }
}
