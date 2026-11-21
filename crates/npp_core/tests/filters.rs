//! Find in Files filters and the folder walk (SRCH-FIF-1). Expected values are derived by hand
//! from Notepad++ v8.9.9: `cutString` (`Parameters.cpp:806-829`), `getAndValidatePatterns`
//! (`ScintillaComponent/FindReplaceDlg.cpp:4368-4380`), `matchInList`, `matchInExcludeDirList`,
//! `allPatternsAreExclusion` (`MISC/Common/Common.cpp:1083-1135`), `getMatchedFileNames`
//! (`Notepad_plus.cpp:1944-1995`): provenance source-derived. The `PathMatchSpec` cases (case
//! folding, `*.*`, `;`) follow Wine's model of that Windows function and stay unverified until a
//! Windows oracle runs.

use npp_core::search::filters::{Entry, Filters, Visitor, Walk, path_match_spec, walk, walk_with};

fn patterns(text: &str) -> Vec<String> {
    Filters::parse(text).patterns().to_vec()
}

#[test]
fn filters_exclude() {
    let filters = Filters::parse("*.cpp *.h !*.bak !\\build");
    assert!(filters.matches_file("a.cpp"));
    assert!(filters.matches_file("a.h"));
    assert!(!filters.matches_file("a.txt"));
    assert!(!filters.matches_file("a.bak"));
    // An exclusion wins wherever it stands in the list.
    assert!(!Filters::parse("!*.bak *.*").matches_file("x.bak"));
    assert!(!Filters::parse("*.* !*.bak").matches_file("x.bak"));
    // `!\folder` is a folder rule for the first level only; `!+\folder` for every level.
    assert!(filters.excludes_folder("build", 1));
    assert!(!filters.excludes_folder("build", 2));
    let every = Filters::parse("*.* !+\\build");
    assert!(every.excludes_folder("build", 1));
    assert!(every.excludes_folder("build", 3));
    assert!(Filters::parse("!\\b*").excludes_folder("build", 1));
    // A folder rule is also tried as a file exclusion, and a file name never matches it.
    assert!(Filters::parse("!\\sub").matches_file("sub"));
    // Too short to be folder rules: `!\` needs 3 units, `!+\` needs 4 (`Common.cpp:1108`, `:1113`).
    assert!(!Filters::parse("!\\").excludes_folder("x", 1));
    assert!(!Filters::parse("!+\\").excludes_folder("+", 1));
    // Files are matched on their names, so a folder in the spec matches nothing.
    assert!(!Filters::parse("src\\*.cpp").matches_file("a.cpp"));
}

#[test]
fn filters_split_on_white_space_and_default() {
    assert_eq!(
        patterns("*.cpp *.h !*.bak !\\folder"),
        ["*.cpp", "*.h", "!*.bak", "!\\folder"]
    );
    assert_eq!(
        patterns("  *.c\t\t*.h\r\n\u{b}\u{c}*.m "),
        ["*.c", "*.h", "*.m"]
    );
    // Empty: the dialog's filter becomes `*.*` (`FindReplaceDlg.cpp:4371-4375`).
    assert_eq!(patterns(""), ["*.*"]);
    assert_eq!(patterns(" \t "), ["*.*"]);
    // Only exclusions: `*.*` goes first (`:4376-4379`). A lone `!` counts as an exclusion
    // there, yet `matchInList` treats it as an inclusion of the name "!".
    assert_eq!(patterns("!*.bak"), ["*.*", "!*.bak"]);
    assert_eq!(patterns("!"), ["*.*", "!"]);
    assert_eq!(patterns("*.c !"), ["*.c", "!"]);
    assert!(Filters::parse("*.c !").matches_file("!"));
    assert!(!Filters::parse("*.c !").matches_file("a.h"));
    // `;` does not split the filter: the pattern reaches PathMatchSpec whole.
    assert_eq!(patterns("*.c;*.h"), ["*.c;*.h"]);
}

#[test]
fn path_match_spec_follows_the_windows_model() {
    // Unverified until a Windows oracle runs (see the file comment).
    assert!(path_match_spec("README", "*.*"));
    assert!(path_match_spec("a.CPP", "*.cpp"));
    assert!(path_match_spec("ÉTÉ.TXT", "été.txt"));
    assert!(path_match_spec("x.h", "*.c;*.h"));
    assert!(path_match_spec("x.h", "*.c; *.h"));
    assert!(!path_match_spec("README", "*.*;*.h"));
    assert!(path_match_spec("a.h", "*.*;*.h"));
    assert!(path_match_spec("abc", "a?c"));
    assert!(!path_match_spec("ac", "a?c"));
    assert!(path_match_spec("", "*"));
    assert!(path_match_spec("ab", "a**"));
    assert!(!path_match_spec("ab", "a"));
    assert!(!path_match_spec("a", "ab"));
}

#[test]
fn a_supplementary_character_takes_two_question_marks() {
    // Wine's mask walk steps by WCHAR (`dlls/kernelbase/path.c`, `path_match_maskW`): U+1F600 is
    // two UTF-16 units, so two `?`. Unverified until a Windows oracle runs.
    assert!(path_match_spec("\u{1F600}.txt", "??.txt"));
    assert!(!path_match_spec("\u{1F600}.txt", "?.txt"));
    assert!(path_match_spec("a\u{1F600}", "a\u{1F600}"));
    assert!(path_match_spec("a\u{1F600}b", "a*b"));
    let inclusion = Filters::parse("??.txt");
    assert!(inclusion.matches_file("\u{1F600}.txt"));
    assert!(!Filters::parse("?.txt").matches_file("\u{1F600}.txt"));
    let exclusion = Filters::parse("*.txt !??.txt");
    assert!(!exclusion.matches_file("\u{1F600}.txt"));
    assert!(exclusion.matches_file("ab\u{1F600}.txt"));
    assert!(Filters::parse("*.txt !?.txt").matches_file("\u{1F600}.txt"));
}

#[test]
fn a_long_pattern_against_a_long_name_ends() {
    // Backtracking over 30 stars would not end; the answer itself is plain: no 'b' in the name.
    let name = "a".repeat(250);
    let spec = format!("{}b", "*a".repeat(30));
    assert!(!path_match_spec(&name, &spec));
    assert!(path_match_spec(&format!("{name}b"), &spec));
}

fn entry(name: &str, folder: bool, hidden: bool) -> Entry {
    Entry {
        name: name.into(),
        folder,
        hidden,
    }
}

/// root: `.`, `..`, a.cpp, .hidden.cpp (hidden file), build/, .git/ (hidden), src/, z.bak,
/// README; build: o.cpp; .git: x.cpp; src: m.h, build/, n.txt; src/build: p.cpp.
fn listing(folder: &str) -> Vec<Entry> {
    match folder {
        "" => vec![
            entry(".", true, false),
            entry("..", true, false),
            entry("a.cpp", false, false),
            entry(".hidden.cpp", false, true),
            entry("build", true, false),
            entry(".git", true, true),
            entry("src", true, false),
            entry("z.bak", false, false),
            entry("README", false, false),
        ],
        "build/" => vec![entry("o.cpp", false, false)],
        ".git/" => vec![entry("x.cpp", false, false)],
        "src/" => vec![
            entry("m.h", false, false),
            entry("build", true, false),
            entry("n.txt", false, false),
        ],
        "src/build/" => vec![entry("p.cpp", false, false)],
        other => panic!("listed an unexpected folder {other:?}"),
    }
}

#[test]
fn the_walk_applies_the_filters_in_order() {
    let filters = Filters::parse("*.cpp *.h !*.bak !\\build");
    let both = Walk {
        sub_folders: true,
        hidden_folders: false,
    };
    // Root children are level 1: build/ is excluded there, src/build/ (level 2) is not. The
    // hidden folder is skipped before anything else; a hidden file is not. Each folder is
    // walked where the listing reaches it.
    assert_eq!(
        walk(&filters, both, listing),
        ["a.cpp", ".hidden.cpp", "src/m.h", "src/build/p.cpp"]
    );
    let hidden = Walk {
        hidden_folders: true,
        ..both
    };
    assert_eq!(
        walk(&filters, hidden, listing),
        [
            "a.cpp",
            ".hidden.cpp",
            ".git/x.cpp",
            "src/m.h",
            "src/build/p.cpp"
        ]
    );
    let every = Filters::parse("*.cpp *.h !*.bak !+\\build");
    assert_eq!(
        walk(&every, both, listing),
        ["a.cpp", ".hidden.cpp", "src/m.h"]
    );
    let flat = Walk {
        sub_folders: false,
        hidden_folders: true,
    };
    assert_eq!(walk(&filters, flat, listing), ["a.cpp", ".hidden.cpp"]);
}

/// The walk as events (`getMatchedFileNames`, `Notepad_plus.cpp:1944-1995`): a file where the
/// listing reaches it, and each folder left once, after its last entry, the searched one last.
#[test]
fn walk_with_names_files_where_it_reaches_them_and_leaves_each_folder_once() {
    struct Events(Vec<String>);
    impl Visitor for Events {
        fn list(&mut self, folder: &str) -> Vec<Entry> {
            match folder {
                "" => vec![
                    entry("a.txt", false, false),
                    entry("sub", true, false),
                    entry("z.txt", false, false),
                ],
                "sub/" => vec![entry("b.txt", false, false)],
                other => panic!("listed an unexpected folder {other:?}"),
            }
        }
        fn file(&mut self, relative: &str) {
            self.0.push(format!("file {relative}"));
        }
        fn leave(&mut self, folder: &str) {
            self.0.push(format!("leave {folder:?}"));
        }
    }
    let mut events = Events(Vec::new());
    let both = Walk {
        sub_folders: true,
        hidden_folders: false,
    };
    walk_with(&Filters::parse("*.*"), both, &mut events);
    assert_eq!(
        events.0,
        [
            "file a.txt",
            "file sub/b.txt",
            "leave \"sub/\"",
            "file z.txt",
            "leave \"\""
        ]
    );
}
