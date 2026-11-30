use super::*;

fn find(view: &str, word: &str, whole_word: bool, match_case: bool) -> Vec<Range<usize>> {
    occurrences(
        &mut Searcher::new(view),
        word,
        whole_word,
        match_case,
        0..view.len(),
    )
    .expect("search")
}

/// `Parameters.cpp:6276-6287`: Notepad++'s defaults are on, case-insensitive, whole word.
#[test]
fn defaults_are_on_whole_word_and_any_case() {
    let settings = Settings::from_config(&Config::default());
    assert_eq!(
        settings,
        Settings {
            enabled: true,
            match_case: false,
            whole_word: true,
            use_find_settings: false,
            on_another_view: false,
        }
    );
    assert_eq!(settings.rules((false, true)), (true, false));
    let find = Settings {
        use_find_settings: true,
        ..settings
    };
    assert_eq!(find.rules((false, true)), (false, true));
}

/// `SmartHighlighter.cpp:127-134`: in whole-word mode only a selection that is exactly the word
/// at the caret highlights.
#[test]
fn whole_word_needs_the_selection_to_be_the_word() {
    let view = "foo foobar foo";
    assert_eq!(word(view, 0..3, 3, true), Some("foo"));
    assert_eq!(
        word(view, 0..3, 0, true),
        Some("foo"),
        "a backward selection"
    );
    assert_eq!(word(view, 0..2, 2, true), None, "part of a word");
    assert_eq!(word(view, 2..5, 5, true), None, "across a space");
    assert_eq!(word(view, 3..4, 4, true), None, "a space is no word");
    assert_eq!(word(view, 3..3, 3, true), None, "nothing selected");
}

/// `SmartHighlighter.cpp:135-141`: otherwise any selection up to its line's length, end of line
/// included.
#[test]
fn otherwise_the_selection_fits_its_line() {
    let view = "ab\r\ncdef\n";
    assert_eq!(word(view, 1..3, 3, false), Some("b\r"));
    assert_eq!(
        word("abcdef\nx\n", 0..7, 7, false),
        None,
        "longer than the caret's line"
    );
    assert_eq!(
        word(view, 0..4, 0, false),
        Some("ab\r\n"),
        "line 0 is 4 with CR LF"
    );
    assert_eq!(
        word(view, 4..9, 4, false),
        Some("cdef\n"),
        "a line counts its LF"
    );
    assert_eq!(
        word(view, 4..9, 9, false),
        None,
        "the caret is on the empty last line"
    );
    assert_eq!(word(view, 3..9, 9, false), None);
}

/// `highlightViewWithWord`'s search: Normal, with the whole-word and case rules.
#[test]
fn occurrences_follow_the_rules() {
    let view = "Foo foo foobar FOO";
    assert_eq!(find(view, "foo", true, false), vec![0..3, 4..7, 15..18]);
    assert_eq!(find(view, "foo", true, true), vec![4..7]);
    assert_eq!(find(view, "foo", false, true), vec![4..7, 8..11]);
    assert_eq!(
        find(view, "a.b", false, false),
        Vec::<Range<usize>>::new(),
        "no regex"
    );
}
