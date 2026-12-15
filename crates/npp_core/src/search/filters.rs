//! Find in Files filters and the folder walk (SRCH-FIF-1), as Notepad++ v8.9.9 parses and applies
//! them: `cutString` (`Parameters.cpp:806-829`), `getAndValidatePatterns`
//! (`ScintillaComponent/FindReplaceDlg.cpp:4368-4380`), `matchInList`, `matchInExcludeDirList`
//! and `allPatternsAreExclusion` (`MISC/Common/Common.cpp:1083-1135`), `getMatchedFileNames`
//! (`Notepad_plus.cpp:1944-1995`).

/// The filter field cut into patterns, with Notepad++'s defaults applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filters {
    patterns: Vec<String>,
}

impl Filters {
    /// Cuts `text` at white space (`std::isspace` in the classic locale: space, tab, LF, VT, FF,
    /// CR). No pattern gives `*.*`; only exclusions (patterns starting with `!`, a lone `!`
    /// included) get `*.*` in front.
    pub fn parse(text: &str) -> Self {
        let mut patterns: Vec<String> = text
            .split([' ', '\t', '\n', '\u{b}', '\u{c}', '\r'])
            .filter(|pattern| !pattern.is_empty())
            .map(String::from)
            .collect();
        if patterns.is_empty() {
            patterns.push("*.*".into());
        } else if patterns.iter().all(|pattern| pattern.starts_with('!')) {
            patterns.insert(0, "*.*".into());
        }
        Filters { patterns }
    }

    /// One pattern as given, never cut: `doOpen`'s wildcard (`NppIO.cpp:519-526`) or a folder
    /// argument's `*` (`:530`).
    pub fn single(pattern: &str) -> Self {
        Filters {
            patterns: vec![pattern.to_owned()],
        }
    }

    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// `matchInList`: a file name matching any exclusion (`!` and at least one more unit) is
    /// out, wherever the exclusion stands; otherwise it is in if any other pattern matches it.
    pub fn matches_file(&self, name: &str) -> bool {
        let mut matched = false;
        for pattern in &self.patterns {
            if units(pattern) > 1 && pattern.starts_with('!') {
                if path_match_spec(name, &pattern[1..]) {
                    return false;
                }
            } else if path_match_spec(name, pattern) {
                matched = true;
            }
        }
        matched
    }

    /// `matchInExcludeDirList`: `!+\spec` excludes a folder at every level, `!\spec` only at
    /// level 1 (the searched folder's own children).
    pub fn excludes_folder(&self, name: &str, level: usize) -> bool {
        self.patterns.iter().any(|pattern| {
            if units(pattern) > 3 && pattern.starts_with("!+\\") {
                path_match_spec(name, &pattern[3..])
            } else if units(pattern) > 2 && pattern.starts_with("!\\") {
                level == 1 && path_match_spec(name, &pattern[2..])
            } else {
                false
            }
        })
    }
}

/// Lengths as Notepad++ counts them, in UTF-16 units.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Windows' `PathMatchSpec`, which Notepad++ calls but does not contain. Modelled on Wine's
/// `PathMatchSpecW` and `path_match_maskW` (`dlls/kernelbase/path.c`; unverified until a Windows
/// oracle runs): `*.*` matches every name; otherwise the spec is a `;`-separated list, each mask
/// after leading spaces, read by UTF-16 unit as Windows does: `*` matches any run of units, `?`
/// one unit (so a supplementary character takes two), and the rest compares after upper-casing.
pub fn path_match_spec(name: &str, spec: &str) -> bool {
    if spec == "*.*" {
        return true;
    }
    let name: Vec<u16> = name.encode_utf16().map(upper).collect();
    spec.split(';')
        .any(|mask| matches_mask(&name, mask.trim_start_matches(' ')))
}

/// A unit's simple upper case: a surrogate, or a character whose upper case is not one BMP
/// character, stays as it is.
fn upper(unit: u16) -> u16 {
    let Some(c) = char::from_u32(unit as u32) else {
        return unit;
    };
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(single), None) if (single as u32) <= 0xFFFF => single as u16,
        _ => unit,
    }
}

/// One mask against an upper-cased name, by dynamic programming rather than Wine's
/// backtracking, which gives the same answer but can take exponential time.
fn matches_mask(name: &[u16], mask: &str) -> bool {
    // reach[i]: the mask read so far matches name[..i].
    let mut reach = vec![false; name.len() + 1];
    reach[0] = true;
    for m in mask.encode_utf16() {
        if m == u16::from(b'*') {
            for i in 1..=name.len() {
                reach[i] |= reach[i - 1];
            }
        } else {
            let m = upper(m);
            for i in (1..=name.len()).rev() {
                reach[i] = reach[i - 1] && (m == u16::from(b'?') || name[i - 1] == m);
            }
            reach[0] = false;
        }
    }
    reach[name.len()]
}

/// One folder entry as the listing gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    /// The platform's hidden mark; only folders are skipped for it.
    pub hidden: bool,
}

/// The dialog's "In all sub-folders" and "In hidden folders".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walk {
    pub sub_folders: bool,
    pub hidden_folders: bool,
}

/// `getMatchedFileNames` over an injected listing: `list(folder)` returns the entries of a
/// folder given relative to the searched one (`""`, then `"src/"`, ...), in the order they are
/// visited. Returns the matching files' relative paths in that order, each sub-folder walked
/// where the listing reaches it. A folder is skipped if hidden (unless `hidden_folders`), then
/// if `sub_folders` is off, then if it is `.` or `..` or a folder rule excludes it.
pub fn walk(filters: &Filters, options: Walk, list: impl FnMut(&str) -> Vec<Entry>) -> Vec<String> {
    struct Collect<L> {
        list: L,
        found: Vec<String>,
    }
    impl<L: FnMut(&str) -> Vec<Entry>> Visitor for Collect<L> {
        fn list(&mut self, folder: &str) -> Vec<Entry> {
            (self.list)(folder)
        }
        fn file(&mut self, relative: &str) {
            self.found.push(relative.to_owned());
        }
        fn leave(&mut self, _folder: &str) {}
    }
    let mut collect = Collect {
        list,
        found: Vec::new(),
    };
    walk_with(filters, options, &mut collect);
    collect.found
}

/// What a walk asks of its caller and tells it, folder by folder.
pub trait Visitor {
    /// The entries of `folder` (`""`, then `"src/"`, ...), in the order they are visited.
    fn list(&mut self, folder: &str) -> Vec<Entry>;
    /// A matching file, by its path relative to the searched folder, where the walk reaches it.
    fn file(&mut self, relative: &str);
    /// Every entry of `folder` was handled; the walk will not name it again.
    fn leave(&mut self, folder: &str);
}

/// `getMatchedFileNames` (`Notepad_plus.cpp:1944-1995`) as events, with the decisions of
/// [`walk`]: each matching file where the listing reaches it, then `leave` once per folder
/// entered, the searched one (`""`) last.
pub fn walk_with(filters: &Filters, options: Walk, visitor: &mut impl Visitor) {
    visit(filters, options, visitor, "", 1);
}

fn visit(filters: &Filters, options: Walk, visitor: &mut impl Visitor, folder: &str, level: usize) {
    for entry in visitor.list(folder) {
        if !entry.folder {
            if filters.matches_file(&entry.name) {
                visitor.file(&format!("{folder}{}", entry.name));
            }
        } else if (options.hidden_folders || !entry.hidden)
            && options.sub_folders
            && entry.name != "."
            && entry.name != ".."
            && !filters.excludes_folder(&entry.name, level)
        {
            let inner = format!("{folder}{}/", entry.name);
            visit(filters, options, visitor, &inner, level + 1);
        }
    }
    visitor.leave(folder);
}
