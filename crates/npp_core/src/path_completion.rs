//! Edit › Auto-Completion › Path Completion (docs/spec/06-commands.md, EDIT-PATHC-1):
//! `AutoCompletion::showPathCompletion` (`ScintillaComponent/AutoCompletion.cpp:534-676` at
//! v8.9.9) with a POSIX root, `/`, where Notepad++ looks for a drive letter and its colon.

/// The bytes before the caret Notepad++ reads, `MAX_PATH` (`AutoCompletion.cpp:612-616`).
pub const LOOKBEHIND: usize = 260;

/// The most directory entries listed (`AutoCompletion.cpp:645`).
pub const MAX_ENTRIES: usize = 2000;

/// What a path names on disk; `None` from the caller's lookup is nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

/// The last [`LOOKBEHIND`] bytes of `text` before `caret`, starting on a character.
pub fn lookbehind(text: &str, caret: usize) -> &str {
    let mut start = caret.saturating_sub(LOOKBEHIND);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..caret]
}

/// The path the user is typing (`getRawPath`, 556-574).
///
/// Notepad++ takes the last colon after a letter that starts the input or follows whitespace, a
/// quote or `(` (`isAllowedBeforeDriveLetter`, 551-554). Tessera takes the last `/` in that
/// position, so a separator inside a path (`a/b`, `http://`) never starts one. As a macOS
/// adaptation, `~/` in that position starts a path too: the caller reads it as the home folder.
pub fn raw_path(input: &str) -> Option<&str> {
    let starts_path = |at: usize| {
        input[..at]
            .chars()
            .next_back()
            .is_none_or(|c| matches!(c, '\'' | '"' | '(') || c.is_whitespace())
    };
    input
        .rmatch_indices('/')
        .map(|(at, _)| match input[..at].strip_suffix('~') {
            Some(home) if starts_path(home.len()) => home.len(),
            _ => at,
        })
        .find(|&at| starts_path(at))
        .map(|at| &input[at..])
}

/// The folder whose entries complete `raw` (`getPathsForPathCompletion`, 576-605): a file, with
/// or without a trailing `/`, has none; a folder lists itself; a partial name lists up to its last
/// `/`.
pub fn folder_to_list(raw: &str, kind: impl Fn(&str) -> Option<Kind>) -> Option<&str> {
    if kind(raw.strip_suffix('/').unwrap_or(raw)) == Some(Kind::File) {
        return None;
    }
    if kind(raw) == Some(Kind::Folder) {
        return Some(raw);
    }
    raw.rfind('/').map(|at| &raw[..at])
}

/// The folder's listing prefix: the folder with one trailing `/` (`addTrailingSlash`, 534-540).
pub fn listing_prefix(folder: &str) -> String {
    if folder.ends_with('/') {
        folder.to_owned()
    } else {
        format!("{folder}/")
    }
}

/// The completion list (`AutoCompletion.cpp:634-668`). `names` are the folder's entries, each
/// with whether it is a folder. Each line is [`listing_prefix`], the name, and a `/` after a
/// folder; `.` and `..` are skipped and at most [`MAX_ENTRIES`] are read. Windows lists NTFS
/// names in order and Scintilla's ignore-case box expects a sorted list (671-673), so Tessera
/// sorts them without case.
pub fn entries(folder: &str, names: impl IntoIterator<Item = (String, bool)>) -> Vec<String> {
    let prefix = listing_prefix(folder);
    let mut names: Vec<(String, bool)> = names
        .into_iter()
        .filter(|(name, _)| name != "." && name != "..")
        .take(MAX_ENTRIES)
        .collect();
    names.sort_by(|(a, _), (b, _)| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b)));
    names
        .into_iter()
        .map(|(name, folder)| format!("{prefix}{name}{}", if folder { "/" } else { "" }))
        .collect()
}

/// The line Scintilla's box selects when it opens on `lines` with `raw` typed
/// (`showAutoCompletion(rawPath.length(), …)`, 671-674): the first line that starts with `raw`,
/// ignoring case (`SCI_AUTOCSETIGNORECASE`, `SCI_AUTOCSETCASEINSENSITIVEBEHAVIOUR`). None when no
/// line does, where the box hides itself (`AutoComplete::Select` with auto-hide on).
pub fn selected(lines: &[String], raw: &str) -> Option<usize> {
    let raw: Vec<char> = raw.chars().flat_map(char::to_lowercase).collect();
    lines.iter().position(|line| {
        let mut line = line.chars().flat_map(char::to_lowercase);
        raw.iter().all(|c| line.next() == Some(*c))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookbehind_keeps_the_last_bytes_on_a_character() {
        assert_eq!(lookbehind("abc", 2), "ab");
        let long = format!("é{}", "x".repeat(LOOKBEHIND - 1));
        // 261 bytes: the cut falls inside "é", so the read starts after it.
        assert_eq!(lookbehind(&long, long.len()), "x".repeat(LOOKBEHIND - 1));
    }

    /// A root starts a path at the input's start or after whitespace, a quote or an opening
    /// parenthesis (`isAllowedBeforeDriveLetter`, 551-554); the last such root wins.
    #[test]
    fn raw_path_starts_at_the_last_root() {
        assert_eq!(raw_path("/Users/me"), Some("/Users/me"));
        assert_eq!(raw_path("open /a b/c"), Some("/a b/c"));
        assert_eq!(raw_path("x \"/tmp/a"), Some("/tmp/a"));
        assert_eq!(raw_path("('/tmp"), Some("/tmp"));
        assert_eq!(raw_path("/a\n/b/c"), Some("/b/c"));
        assert_eq!(raw_path("see /a then /b"), Some("/b"));
        assert_eq!(raw_path("http://x"), None);
        assert_eq!(raw_path("a/b"), None);
        assert_eq!(raw_path("no path"), None);
        // `~/` starts a path where `/` would (macOS adaptation); `a~/b` does not.
        assert_eq!(raw_path("open ~/Doc"), Some("~/Doc"));
        assert_eq!(raw_path("~/"), Some("~/"));
        assert_eq!(raw_path("(~/a/b"), Some("~/a/b"));
        assert_eq!(raw_path("a~/b"), None);
    }

    fn disk(path: &str) -> Option<Kind> {
        match path {
            "/" | "/Users" | "/Users/" | "/Users/me" | "/Users/me/" => Some(Kind::Folder),
            "/Users/me/notes.txt" => Some(Kind::File),
            _ => None,
        }
    }

    #[test]
    fn folder_to_list_follows_get_paths_for_path_completion() {
        // A file, with or without a trailing slash: nothing (583-586).
        assert_eq!(folder_to_list("/Users/me/notes.txt", disk), None);
        assert_eq!(folder_to_list("/Users/me/notes.txt/", disk), None);
        // A folder lists itself (587-592).
        assert_eq!(folder_to_list("/Users/me", disk), Some("/Users/me"));
        assert_eq!(folder_to_list("/Users/", disk), Some("/Users/"));
        assert_eq!(folder_to_list("/", disk), Some("/"));
        // A partial name lists up to its last separator (595-603).
        assert_eq!(folder_to_list("/Users/me/no", disk), Some("/Users/me"));
        assert_eq!(folder_to_list("/Us", disk), Some(""));
    }

    #[test]
    fn listing_prefix_adds_one_slash() {
        assert_eq!(listing_prefix(""), "/");
        assert_eq!(listing_prefix("/"), "/");
        assert_eq!(listing_prefix("/Users/me"), "/Users/me/");
        assert_eq!(listing_prefix("/Users/me/"), "/Users/me/");
    }

    /// Each entry is the prefix, the name and a `/` for a folder; `.` and `..` are skipped
    /// (652-661). Sorted without case, the order Scintilla's ignore-case box expects (671-673).
    #[test]
    fn entries_list_full_paths_folders_with_a_slash() {
        let names = [
            ("b.txt".to_owned(), false),
            (".".to_owned(), true),
            ("..".to_owned(), true),
            ("Apps".to_owned(), true),
            ("a.md".to_owned(), false),
        ];
        assert_eq!(
            entries("/Users/me", names),
            ["/Users/me/a.md", "/Users/me/Apps/", "/Users/me/b.txt"]
        );
        let many = (0..MAX_ENTRIES + 5).map(|i| (format!("f{i:05}"), false));
        assert_eq!(entries("", many).len(), MAX_ENTRIES);
    }

    /// The box opens on the first line starting with the typed path, ignoring case, and hides
    /// when none does (671-674, `AutoComplete::Select`).
    #[test]
    fn the_box_selects_the_first_prefix_match() {
        let lines = ["/u/a.md", "/u/Apps/", "/u/b.txt", "/u/notes"].map(str::to_owned);
        assert_eq!(selected(&lines, "/u/"), Some(0));
        assert_eq!(selected(&lines, "/u/AP"), Some(1));
        assert_eq!(selected(&lines, "/u/n"), Some(3));
        assert_eq!(
            selected(&lines, "/u/ots"),
            None,
            "a match inside a name is no match"
        );
        assert_eq!(selected(&lines, "/u/notes.txt"), None);
    }
}
