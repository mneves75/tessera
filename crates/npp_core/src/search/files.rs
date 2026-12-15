//! Find in Files and Replace in Files on one file's bytes (SRCH-FIF-1, M3 ticket 9): the file is
//! loaded as opening it would (`doc::load`, ENC-LOAD-1), searched on its Notepad++ view, and for
//! Replace in Files written back in its own format. `findInFiles` and `replaceInFilelist`
//! (`Notepad_plus.cpp:2049-2180`, `:2266-2400`) run `processAll` with `isEntire` on each file;
//! the walk and the writes are the app's.

use std::ops::Range;

use super::finder::HitLines;
use super::{Error, Options, Searcher};
use crate::doc::{self, Format, LoadOptions};

/// One file's Find in Files result: only the hit-bearing lines, never the whole view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub lines: HitLines,
    pub hits: Vec<Range<usize>>,
}

/// The whole document, whatever the direction, Wrap around and In selection (`isEntire`).
fn entire(options: &Options) -> Options {
    Options {
        wrap: true,
        in_selection: false,
        ..options.clone()
    }
}

/// Searches `bytes` as a document. None when the bytes do not load or have no view (a lone CR
/// in the text, which Tessera's view cannot hold); Notepad++ would search those, Tessera skips
/// them.
pub fn search(
    bytes: &[u8],
    load: &LoadOptions,
    query: &str,
    options: &Options,
) -> Option<Result<Found, Error>> {
    let loaded = doc::load(bytes, load).ok()?;
    let view = doc::view(&loaded.text, &loaded.format).ok()?;
    let mut searcher = Searcher::new(view.text());
    Some(
        searcher
            .find_all(query, &entire(options), 0..0)
            .map(|hits| {
                let lines = HitLines::extract(view.text(), &hits);
                Found { lines, hits }
            }),
    )
}

/// What Replace in Files does to one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rewrite {
    /// Nothing matched: the file is not written (`if (nbReplaced)`, `Notepad_plus.cpp:2132`).
    Unchanged,
    /// The bytes do not load back to themselves (a lossy decode, ENC-EX-7), or have no view: the
    /// file is never rewritten, whatever it holds (data safety, an exception to Notepad++,
    /// which saves what it decoded).
    Skipped,
    /// The replaced text cannot be written in the file's format, or holds a character its code
    /// page lacks (CFG-DEV-11): not written.
    Unencodable,
    /// The bytes to write, in the file's own format, and the occurrences replaced.
    Replaced { bytes: Vec<u8>, count: usize },
}

/// Replace All on `bytes` as a document (`processAll(ProcessReplaceAll)` with `isEntire`): the
/// replaced text is written back with the file's encoding, BOM, EOL mode and its other breaks
/// where they were.
pub fn replace(
    bytes: &[u8],
    load: &LoadOptions,
    query: &str,
    replacement: &str,
    options: &Options,
) -> Result<Rewrite, Error> {
    let Ok(loaded) = doc::load(bytes, load) else {
        return Ok(Rewrite::Skipped);
    };
    if !loaded.lossless {
        return Ok(Rewrite::Skipped);
    }
    let Ok(view) = doc::view(&loaded.text, &loaded.format) else {
        return Ok(Rewrite::Skipped);
    };
    let mut searcher = Searcher::new(view.text());
    let done = searcher.replace_all(query, replacement, &entire(options), 0..0)?;
    if done.count == 0 {
        return match done.stopped {
            Some(error) => Err(error),
            None => Ok(Rewrite::Unchanged),
        };
    }
    if let Some(error) = done.stopped {
        return Err(error);
    }
    let edits: Vec<(Range<usize>, &str)> = done
        .edits
        .iter()
        .map(|(range, text)| (range.clone(), text.as_str()))
        .collect();
    let Ok(applied) = view.apply(&edits) else {
        return Ok(Rewrite::Skipped);
    };
    let mut text = loaded.text;
    for (range, with) in applied.edits.iter().rev() {
        text.replace_range(range.clone(), with);
    }
    let format = Format {
        exceptions: applied.exceptions,
        ..loaded.format
    };
    // The bytes must be the searcher's view of the replaced text: anything else is a bug that
    // would corrupt the file, so it is not written.
    match doc::view(&text, &format) {
        Ok(written) if written.text() == searcher.text() => {}
        _ => return Ok(Rewrite::Skipped),
    }
    let Ok(bytes) = doc::encode(&text, &format) else {
        return Ok(Rewrite::Unencodable);
    };
    // CFG-DEV-11: a character the code page lacks would be written as another (ENC-CP-1's best
    // fit or default byte); the file is left as it is instead, as no save writes a substitute
    // unasked (ENC-SAVE-1, MAC-SAVE-1). Breaks are ASCII, so the LF text decides.
    if let Some(page) = format.code_page
        && page.decode(&page.encode(&text)) != text
    {
        return Ok(Rewrite::Unencodable);
    }
    Ok(Rewrite::Replaced {
        bytes,
        count: done.count,
    })
}
