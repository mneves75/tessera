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
/// `PathMatchSpecW` (unverified until a Windows oracle runs): `*.*` matches every name; otherwise
/// the spec is a `;`-separated list, each mask after leading spaces, where `*` matches any run,
/// `?` one character, and the rest compares case-insensitively.
pub fn path_match_spec(name: &str, spec: &str) -> bool {
    if spec == "*.*" {
        return true;
    }
    let name: Vec<char> = name.chars().map(upper).collect();
    spec.split(';')
        .any(|mask| matches_mask(&name, mask.trim_start_matches(' ')))
}

fn upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

/// One mask against an upper-cased name, by dynamic programming rather than Wine's
/// backtracking, which gives the same answer but can take exponential time.
fn matches_mask(name: &[char], mask: &str) -> bool {
    // reach[i]: the mask read so far matches name[..i].
    let mut reach = vec![false; name.len() + 1];
    reach[0] = true;
    for m in mask.chars() {
        match m {
            '*' => {
                for i in 1..=name.len() {
                    reach[i] |= reach[i - 1];
                }
            }
            _ => {
                let m = upper(m);
                for i in (1..=name.len()).rev() {
                    reach[i] = reach[i - 1] && (m == '?' || name[i - 1] == m);
                }
                reach[0] = false;
            }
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
pub fn walk(
    filters: &Filters,
    options: Walk,
    mut list: impl FnMut(&str) -> Vec<Entry>,
) -> Vec<String> {
    let mut found = Vec::new();
    walk_folder(filters, options, &mut list, "", 1, &mut found);
    found
}

fn walk_folder(
    filters: &Filters,
    options: Walk,
    list: &mut impl FnMut(&str) -> Vec<Entry>,
    folder: &str,
    level: usize,
    found: &mut Vec<String>,
) {
    for entry in list(folder) {
        if !entry.folder {
            if filters.matches_file(&entry.name) {
                found.push(format!("{folder}{}", entry.name));
            }
        } else if (options.hidden_folders || !entry.hidden)
            && options.sub_folders
            && entry.name != "."
            && entry.name != ".."
            && !filters.excludes_folder(&entry.name, level)
        {
            let inner = format!("{folder}{}/", entry.name);
            walk_folder(filters, options, list, &inner, level + 1, found);
        }
    }
}
