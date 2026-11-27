use super::*;
use crate::formats::config::Config;

fn config(xml: &str) -> Config {
    Config::parse(xml.as_bytes()).expect("config")
}

#[test]
fn find_history_reads_and_writes_every_attribute() {
    let mut config = config(
        r#"<NotepadPlus><FindHistory nbMaxFindHistoryPath="5" nbMaxFindHistoryFilter="40"
        nbMaxFindHistoryFind="7" nbMaxFindHistoryReplace="3" matchWord="yes" matchCase="yes"
        wrap="no" directionDown="no" fifRecuisive="no" fifInHiddenFolder="yes"
        fifProjectPanel1="yes" fifProjectPanel2="no" fifProjectPanel3="yes"
        fifFilterFollowsDoc="yes" searchMode="2" transparencyMode="2" transparency="90"
        dotMatchesNewline="yes" isSearch2ButtonsMode="yes" regexBackward4PowerUser="yes"
        bookmarkLine="yes" purge="yes" incrementalMatchCase="yes"
        incrementalHighlightAll="yes" incrementalCount="no" /></NotepadPlus>"#,
    );
    let read = FindHistory::read(&config);
    assert_eq!(
        read.history,
        History {
            match_word: true,
            match_case: true,
            wrap: false,
            direction_down: false,
            dot_matches_newline: true,
            mode: Mode::Regex,
            bookmark_line: true,
            purge: true,
        }
    );
    // `:3931-3945`: above its bound a cap is the bound (filters' is 20).
    assert_eq!(
        read.caps,
        Caps {
            paths: 5,
            filters: 20,
            finds: 7,
            replaces: 3
        }
    );
    assert!(!read.fif_recursive && read.fif_hidden && read.fif_filter_follows_doc);
    assert_eq!(read.fif_projects, [true, false, true]);
    assert_eq!(read.transparency_mode, Transparency::Always);
    assert_eq!(read.transparency, 90);
    assert!(read.two_buttons && read.regex_backward);
    assert_eq!(
        read.incremental,
        Incremental {
            match_case: true,
            highlight_all: true,
            count: false
        }
    );

    let mut changed = read.clone();
    changed.history = History::default();
    changed.fif_recursive = true;
    changed.fif_projects = [false; 3];
    changed.transparency_mode = Transparency::None;
    changed.transparency = 150;
    changed.two_buttons = false;
    changed.incremental.count = true;
    changed.write(&mut config);
    let back = FindHistory::read(&Config::parse(&config.to_bytes()).expect("written"));
    assert_eq!(back, changed);
}

#[test]
fn defaults_are_notepad_plus_plus_members() {
    let read = FindHistory::read(&Config::default());
    assert_eq!(read.history, History::default());
    assert_eq!(read.transparency_mode, Transparency::OnLosingFocus);
    assert_eq!(read.transparency, 150);
    assert!(read.fif_recursive && !read.fif_hidden && !read.two_buttons);
    assert_eq!(
        read.incremental,
        Incremental {
            match_case: false,
            highlight_all: false,
            count: true
        }
    );
    let searching = Searching::read(&Config::default());
    assert_eq!(
        searching,
        Searching {
            monospaced_font: false,
            fill_with_selected: true,
            fill_select_caret: true,
            always_visible: false,
            confirm_replace_in_open_docs: true,
            replace_stops: false,
            in_selection_threshold: 1024,
            fill_threshold: 1024,
            fill_dir_from_active_doc: false,
        }
    );
    assert_eq!(
        Finder::read(&Config::default()),
        Finder {
            wrapped_lines: false,
            purge_before_every_search: false,
            one_entry_per_line: true,
            ignore_unsaved_in_open_files: false,
        }
    );
}

#[test]
fn alpha_follows_the_mode_and_the_slider_range() {
    let mut history = FindHistory::read(&Config::default());
    assert_eq!(history.alpha(true), 1.0);
    assert_eq!(history.alpha(false), 150.0 / 255.0);
    history.transparency = 5;
    assert_eq!(
        history.alpha(false),
        20.0 / 255.0,
        "the slider's least is 20"
    );
    history.transparency_mode = Transparency::Always;
    assert_eq!(history.alpha(true), 20.0 / 255.0);
    history.transparency_mode = Transparency::None;
    assert_eq!(history.alpha(false), 1.0);
}

#[test]
fn fill_dedups_and_keeps_an_empty_first_field() {
    let list = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let (combo, field) = fill(&list(&["foo", "Bar", "FOO", ""]));
    assert_eq!(combo, list(&["foo", "Bar"]));
    assert_eq!(field, "foo");
    let (combo, field) = fill(&list(&["", "x"]));
    assert_eq!(combo, list(&["x"]));
    assert_eq!(field, "", "an empty first entry leaves the field empty");
    assert_eq!(fill(&[]), (Vec::new(), String::new()));
}

#[test]
fn save_caps_skips_long_entries_and_saves_an_empty_field() {
    let long = "x".repeat(MAX_LENGTH_TO_SAVE);
    let just = "y".repeat(MAX_LENGTH_TO_SAVE - 1);
    let combo = vec!["a".to_owned(), long.clone(), just.clone(), "b".to_owned()];
    assert_eq!(save(&combo, "a", 3, false), ["a".to_owned(), just.clone()]);
    assert_eq!(
        save(&combo, "", 2, true),
        [String::new(), "a".to_owned()],
        "the empty first entry comes on top of the bound's entries"
    );
    assert_eq!(save(&combo, "", 2, false), ["a".to_owned()]);
    assert!(save(&combo, "a", 0, true).is_empty());
}

#[test]
fn window_position_restores_only_a_height() {
    let mut config = config(
        r#"<NotepadPlus><GUIConfigs><GUIConfig name="FindWindowPosition" left="10" top="20"
        right="510" bottom="20" isLessModeOn="yes" /></GUIConfigs></NotepadPlus>"#,
    );
    let read = WindowPosition::read(&config);
    assert!(read.less_mode);
    assert_eq!(read.origin_and_width(), None, "a zero height is no frame");
    let placed = WindowPosition {
        left: -40,
        top: 30,
        right: 520,
        bottom: 290,
        less_mode: false,
    };
    placed.write(&mut config);
    let back = WindowPosition::read(&Config::parse(&config.to_bytes()).expect("written"));
    assert_eq!(back, placed);
    assert_eq!(back.origin_and_width(), Some((-40, 30, 560)));
}

#[test]
fn a_frame_off_every_screen_is_centred_on_the_nearest() {
    let screens = [[0, 25, 1440, 900], [1440, 0, 3360, 1080]];
    let seen = [100, 120, 660, 420];
    assert_eq!(WindowPosition::viewable(seen, &screens), seen);
    assert_eq!(
        WindowPosition::viewable([1500, 100, 2060, 400], &screens),
        [1500, 100, 2060, 400],
        "the second screen shows it"
    );
    // The title bar above the usable area (under the menu bar): centred on that screen.
    assert_eq!(
        WindowPosition::viewable([100, 0, 660, 300], &screens),
        [440, 312, 1000, 612]
    );
    // Off every screen, nearest the first: centred there.
    assert_eq!(
        WindowPosition::viewable([-3000, 200, -2440, 500], &screens),
        [440, 312, 1000, 612]
    );
    // Only a sliver inside the right edge: not two title bars' width.
    assert_eq!(
        WindowPosition::viewable([3340, 100, 3900, 400], &screens),
        [2120, 390, 2680, 690]
    );
    assert_eq!(WindowPosition::viewable(seen, &[]), seen);
}

#[test]
fn finder_toggles_write_their_fields() {
    let mut config = Config::default();
    let mut finder = Finder::read(&config);
    finder.wrapped_lines = true;
    finder.purge_before_every_search = true;
    finder.one_entry_per_line = false;
    finder.write(&mut config);
    assert_eq!(Finder::read(&config), finder);
}

#[test]
fn the_filter_follows_the_language_extensions() {
    assert_eq!(filter_following(Some("cpp  cxx\th")), "*.cpp *.cxx *.h ");
    assert_eq!(filter_following(Some("  ")), "*.*");
    assert_eq!(filter_following(None), "*.*");
}

#[test]
fn the_working_folder_follows_open_save_dir() {
    let mut config = Config::default();
    assert_eq!(
        working_folder(&config, Some("/doc")),
        Some("/doc".to_owned())
    );
    assert_eq!(working_folder(&config, None), None);
    config.set("openSaveDir", Some("defaultDirPath"), "/mine");
    config.set("openSaveDir", Some("lastUsedDirPath"), "/last");
    config.set("openSaveDir", Some("value"), "2");
    assert_eq!(
        working_folder(&config, Some("/doc")),
        Some("/mine".to_owned())
    );
    config.set("openSaveDir", Some("value"), "1");
    assert_eq!(
        working_folder(&config, Some("/doc")),
        Some("/last".to_owned())
    );
}
