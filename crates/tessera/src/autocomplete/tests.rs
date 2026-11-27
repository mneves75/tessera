//! EDIT-AC-1 in the app: the shipped files, the four Auto-Completion commands, and typing.

use editor::{Editor, MultiBufferOffset};
use gpui::{Entity, KeyBinding, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{MultiWorkspace, Workspace};

use super::*;
use crate::highlight::tests::{command, file, menu, window_with};

/// A window on a new file `name` holding `text`, the caret at its end, the editor focused.
async fn editing(
    name: &str,
    text: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    WindowHandle<MultiWorkspace>,
    Entity<Workspace>,
    Entity<Editor>,
) {
    let (folder, path) = file(name, text);
    let (window, workspace, editor) = window_with(path, cx).await;
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let end = MultiBufferOffset(text.len());
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([end..end])
                });
                window.focus(&editor.focus_handle(cx), cx);
            })
        })
        .expect("window");
    cx.run_until_parked();
    (folder, window, workspace, editor)
}

/// The words of the completion menu, in its order; empty when it is closed.
fn listed(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Vec<String> {
    editor.read_with(cx, |editor, _| words(editor))
}

fn words(editor: &Editor) -> Vec<String> {
    editor
        .current_completions()
        .unwrap_or_default()
        .into_iter()
        .map(|completion| completion.new_text)
        .collect()
}

/// The call tip shown in `editor`: its text as drawn and its current overload.
fn tip(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Option<(String, usize)> {
    cx.update(|cx| {
        let state = state(editor.entity_id(), cx);
        let state = state.borrow();
        state.shown.as_ref()?;
        let mut loaded = state.loaded.clone()?;
        let shown = loaded.show()?;
        Some((display_text(&shown).0, loaded.overload))
    })
}

/// Every shipped `autoCompletion` file parses and is some language's, as `getApiFileName` names
/// it; JavaScript reads `javascript.xml` (`AutoCompletion.cpp:1256-1257`) and Normal Text none.
/// `coffee.xml` is no language's: CoffeeScript asks for `coffeescript.xml`
/// (`ScintillaEditView.cpp:162`), which the installer never ships (`autoCompletion.nsh:128`).
#[gpui::test]
fn every_shipped_file_is_a_languages(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut unused = Vec::new();
        for (stem, bytes) in FILES {
            assert!(api::parse(bytes).is_some(), "{stem}.xml parses");
            let lang = LangType::ALL.iter().copied().find(|&lang| {
                lang != LangType::User && api_name(lang, "").eq_ignore_ascii_case(stem)
            });
            match lang {
                Some(lang) => assert!(api_for(lang, "", cx).is_some(), "{stem}.xml"),
                None => unused.push(stem),
            }
        }
        assert_eq!(unused, ["coffee"]);
        assert!(api_for(LangType::Coffeescript, "", cx).is_none());
        assert!(api_for(LangType::Javascript, "", cx).is_some());
        assert!(api_for(LangType::Text, "", cx).is_none());
        assert!(api_for(LangType::User, "no such UDL", cx).is_none());
    });
}

/// IDM_EDIT_AUTOCOMPLETE (`showApiComplete`): the keywords of c.xml in Notepad++'s order from
/// the first one the word starts, which is selected; choosing it replaces the word before the
/// caret. A file with no `autoCompletion` file gets no list.
#[gpui::test]
async fn api_xml_completes_function(cx: &mut TestAppContext) {
    let (_folder, window, workspace, editor) = editing("x.c", "int x = fop", cx).await;
    // A typing list open first: the command still asks for the keyword list.
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.show_completions(&editor::actions::ShowCompletions, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
    assert!(!listed(&editor, cx).is_empty(), "a typing list");
    menu(command("IDM_EDIT_AUTOCOMPLETE"), window, &workspace, cx);
    let words = listed(&editor, cx);
    let api = cx.update(|cx| api_for(LangType::C, "", cx)).expect("c.xml");
    let settings = WordSettings {
        ignore_numbers: true,
        normal_text: false,
    };
    let all: Vec<String> = api::completions(Some(&api), "fop", 3, Source::Api, settings)
        .into_iter()
        .map(|c| c.word)
        .filter(|w| !w.is_empty())
        .collect();
    let from = all.iter().position(|w| w == "fopen").expect("listed");
    assert_eq!(words, all[from..], "from fopen on, in Notepad++'s order");
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let action = editor::actions::ConfirmCompletion { item_ix: None };
                editor.confirm_completion(&action, window, cx)
            })
        })
        .expect("window")
        .expect("a completion")
        .await
        .expect("confirmed");
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.text(cx)),
        "int x = fopen"
    );

    let (_folder, window, workspace, editor) = editing("x.txt", "hello he", cx).await;
    menu(command("IDM_EDIT_AUTOCOMPLETE"), window, &workspace, cx);
    assert!(listed(&editor, cx).is_empty(), "no list without a file");
    // Word Completion is still Zed's action, and still opens.
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.show_word_completions(&editor::actions::ShowWordCompletions, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
    assert_eq!(listed(&editor, cx), ["hello"]);
}

/// IDM_EDIT_FUNCCALLTIP and its Previous and Next: the tip of the call at the caret, its
/// overloads cycled while it shows; with no tip, Next does nothing.
#[gpui::test]
async fn function_parameters_hint_and_overloads(cx: &mut TestAppContext) {
    let (_folder, window, workspace, editor) = editing("x.sql", "select convert(x, ", cx).await;
    menu(command("IDM_EDIT_FUNCCALLTIP_NEXT"), window, &workspace, cx);
    assert_eq!(tip(&editor, cx), None, "no tip to move on");
    menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
    let descr = "converts a character string from one character set to another";
    assert_eq!(
        tip(&editor, cx),
        Some((
            format!("\u{25b2}1 of 2\u{25bc}CHAR convert (CHAR str, CHAR dest_char_set)\n{descr}"),
            0
        ))
    );
    // The block is painted: a quad in the tip's background appears.
    let tip_quads = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                let background = cx.theme().colors().elevated_surface_background;
                window
                    .painted_quads()
                    .iter()
                    .filter(|quad| quad.background == background.into())
                    .count()
            })
            .expect("window")
    };
    let with_tip = tip_quads(cx);
    let overload = |cx: &mut TestAppContext| tip(&editor, cx).map(|(_, overload)| overload);
    menu(command("IDM_EDIT_FUNCCALLTIP_NEXT"), window, &workspace, cx);
    assert_eq!(overload(cx), Some(1));
    menu(command("IDM_EDIT_FUNCCALLTIP_NEXT"), window, &workspace, cx);
    assert_eq!(overload(cx), Some(0));
    menu(
        command("IDM_EDIT_FUNCCALLTIP_PREVIOUS"),
        window,
        &workspace,
        cx,
    );
    assert_eq!(overload(cx), Some(1));
    window
        .update(cx, |_, _, cx| {
            editor.update(cx, close);
        })
        .expect("window");
    cx.run_until_parked();
    assert!(with_tip > tip_quads(cx), "the tip was painted, and is gone");

    // A Plain Text file has no file, so no tip.
    let (_folder, window, workspace, editor) = editing("x.txt", "convert(x, ", cx).await;
    menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
    assert_eq!(tip(&editor, cx), None);
}

/// Typing, with Notepad++'s defaults (`AutoCompletion::update`, `:1047-1084`): a word character
/// opens the keyword and word list; `(` and `,` show and move the tip, which then takes the
/// characters typed; keys other than the sideways arrows and Backspace close it
/// (`ScintillaBase.cxx:186-201`).
#[gpui::test]
async fn typing_shows_tips_and_lists(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "int fopen_count;\n", cx).await;
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("escape", editor::actions::Cancel, Some("Editor")),
            KeyBinding::new("left", editor::actions::MoveLeft, Some("Editor")),
            KeyBinding::new("up", zed_actions::editor::MoveUp, Some("Editor")),
        ])
    });
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    // One key at a time, each list shown before the next key: the list follows the word.
    cx.simulate_input("f");
    cx.run_until_parked();
    let listed = editor.read_with(cx, |editor, _| words(editor));
    assert!(
        listed.contains(&"for".to_owned()),
        "f lists for: {listed:?}"
    );
    cx.simulate_input("op");
    cx.run_until_parked();
    let listed = editor.read_with(cx, |editor, _| words(editor));
    assert!(
        !listed.contains(&"for".to_owned()),
        "fop does not: {listed:?}"
    );
    assert!(
        listed.contains(&"fopen".to_owned()),
        "a keyword: {listed:?}"
    );
    assert!(
        listed.contains(&"fopen_count".to_owned()),
        "a document word: {listed:?}"
    );
    cx.simulate_keystrokes("escape");
    cx.simulate_input("en(");
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let state = state(editor.entity_id(), cx);
            let state = state.borrow();
            state.shown.as_ref()?;
            state
                .loaded
                .as_ref()
                .map(|tip| (tip.name.clone(), tip.param))
        })
    };
    assert_eq!(shown(cx), Some(("fopen".to_owned(), 0)));
    cx.simulate_input("a, b");
    cx.run_until_parked();
    assert_eq!(shown(cx), Some(("fopen".to_owned(), 1)));
    let menu_open =
        |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| !words(editor).is_empty());
    assert!(!menu_open(cx), "the tip took the characters");
    cx.simulate_keystrokes("left");
    cx.run_until_parked();
    assert!(shown(cx).is_some(), "the tip survives a move sideways");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(shown(cx), None, "Escape closes it");
    cx.simulate_input(",");
    cx.run_until_parked();
    assert!(shown(cx).is_some());
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(shown(cx), None, "a move up closes it");
}

/// A language change closes the call tip and forgets the loaded function
/// (`setLanguageXML`, `FunctionCallTip.cpp:77-87`, called from `AutoCompletion.cpp:1180-1186`
/// even for a language with no file): after Language > Normal Text, Next cycles nothing.
#[gpui::test]
async fn a_language_change_closes_the_tip(cx: &mut TestAppContext) {
    let (_folder, window, workspace, editor) = editing("x.sql", "select convert(x, ", cx).await;
    menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
    assert!(tip(&editor, cx).is_some(), "the tip shows");
    menu(command("IDM_LANG_TEXT"), window, &workspace, cx);
    assert_eq!(tip(&editor, cx), None, "the tip is closed");
    menu(command("IDM_EDIT_FUNCCALLTIP_NEXT"), window, &workspace, cx);
    assert_eq!(tip(&editor, cx), None, "Next has no tip to cycle");
    let loaded = cx.update(|cx| state(editor.entity_id(), cx).borrow().loaded.clone());
    assert_eq!(loaded, None, "the loaded function is forgotten");
}

/// A language change closes the tip even when the new language takes the same
/// `autoCompletion` file: `AutoCompletion::setLanguage` returns early only for the same
/// `LangType` (`AutoCompletion.cpp:1101-1104`), and otherwise calls `setLanguageXML`, which
/// closes the tip (`FunctionCallTip.cpp:77-87`). Here SQL becomes a UDL named `sql`, whose file
/// is SQL's too (`getApiFileName`, `:1236-1260`).
#[gpui::test]
async fn a_language_change_to_the_same_file_closes_the_tip(cx: &mut TestAppContext) {
    let (_folder, window, workspace, editor) = editing("x.sql", "select convert(x, ", cx).await;
    menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
    assert!(tip(&editor, cx).is_some(), "the tip shows");
    let buffer = crate::highlight::tests::buffer_of(&editor, cx);
    cx.update(|cx| crate::highlight::set_language(&buffer, LangType::User, "sql", cx));
    cx.run_until_parked();
    assert_eq!(tip(&editor, cx), None, "the tip is closed");
}

/// A mouse-down in the text closes the call tip, even on its row after where it opened:
/// Scintilla cancels it on every button down (`ScintillaBase::ButtonDownWithModifiers` and
/// `CancelModes`, `ScintillaBase.cxx:585-593`). Keys it survives still keep it.
#[gpui::test]
async fn a_click_closes_the_tip(cx: &mut TestAppContext) {
    let text = "select convert(a, b); x";
    let (_folder, window, workspace, editor) = editing("x.sql", text, cx).await;
    let open = "select convert(".len();
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let at = MultiBufferOffset(open);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([at..at])
                });
            })
        })
        .expect("window");
    menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
    assert!(tip(&editor, cx).is_some(), "the tip shows");
    let bounds = editor
        .read_with(cx, |editor, _| editor.last_bounds().copied())
        .expect("the editor is laid out");
    // Past the end of the first row, which puts the caret after `x`, on the tip's row.
    let past_the_end = gpui::point(
        bounds.origin.x + bounds.size.width * 0.6,
        bounds.origin.y + gpui::px(4.),
    );
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.simulate_click(past_the_end, gpui::Modifiers::none());
    cx.run_until_parked();
    let at = editor.read_with(cx, caret);
    assert_eq!(at, text.len(), "the click moved the caret along the row");
    assert!(
        cx.update(|_, cx| state(editor.entity_id(), cx).borrow().shown.is_none()),
        "the click closed the tip"
    );
}

/// Every button down closes the tip, also one that leaves the caret where it is: the left
/// button, with Shift too, and the right one (`RightButtonDownWithModifiers`,
/// `ScintillaBase.cxx:595-598`). A click leaves nothing behind that closes a tip shown after it:
/// a move sideways still keeps that one.
#[gpui::test]
async fn clicks_of_every_kind_close_the_tip(cx: &mut TestAppContext) {
    let text = "select convert(a, ";
    let (_folder, window, workspace, editor) = editing("x.sql", text, cx).await;
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("escape", editor::actions::Cancel, Some("Editor")),
            KeyBinding::new("right", editor::actions::MoveRight, Some("Editor")),
        ])
    });
    let open = "select convert(".len();
    let place = |offset: usize, cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let at = MultiBufferOffset(offset);
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([at..at])
                    });
                })
            })
            .expect("window");
        cx.run_until_parked();
    };
    let bounds = editor
        .read_with(cx, |editor, _| editor.last_bounds().copied())
        .expect("the editor is laid out");
    // Past the end of the row, where the caret already is.
    let past_the_end = gpui::point(
        bounds.origin.x + bounds.size.width * 0.6,
        bounds.origin.y + gpui::px(4.),
    );
    let shown = |cx: &mut TestAppContext| {
        cx.update(|cx| state(editor.entity_id(), cx).borrow().shown.is_some())
    };
    let kinds = [
        ("left", gpui::MouseButton::Left, gpui::Modifiers::none()),
        ("shift", gpui::MouseButton::Left, gpui::Modifiers::shift()),
        ("right", gpui::MouseButton::Right, gpui::Modifiers::none()),
    ];
    for (kind, button, modifiers) in kinds {
        menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
        assert!(shown(cx), "{kind}: the tip shows");
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.simulate_mouse_down(past_the_end, button, modifiers);
        visual.simulate_mouse_up(past_the_end, button, modifiers);
        visual.run_until_parked();
        let at = editor.read_with(visual, caret);
        assert_eq!(at, text.len(), "{kind}: the caret stayed");
        assert!(!shown(cx), "{kind}: the click closed the tip");
        if button == gpui::MouseButton::Left {
            // The click's selection ended with the button: a tip shown after it lives on
            // through a move sideways. (The right button opens a context menu, which takes keys.)
            // Opened just after `(`, so a move right stays after where it opened.
            place(open, cx);
            menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
            let visual = &mut VisualTestContext::from_window(window.into(), cx);
            visual.simulate_keystrokes("right");
            visual.run_until_parked();
            assert!(
                shown(cx),
                "{kind}: a move sideways after the click keeps the tip"
            );
            let visual = &mut VisualTestContext::from_window(window.into(), cx);
            visual.simulate_keystrokes("escape");
            visual.run_until_parked();
            place(text.len(), cx);
        }
    }
}

/// A right-click inside the selection closes the tip too: Scintilla cancels it on every right
/// button down (`RightButtonDownWithModifiers`, `ScintillaBase.cxx:596-599`), but Zed leaves a
/// selection that holds the click as it is (`mouse_context_menu.rs:193-199`), so no selection
/// change reports it.
#[gpui::test]
async fn a_right_click_in_the_selection_closes_the_tip(cx: &mut TestAppContext) {
    // Selected from the start to the caret, which is in a call on the second row.
    let text = "select 1;\nselect convert(a, ";
    let (_folder, window, workspace, editor) = editing("x.sql", text, cx).await;
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(text.len())])
                });
            })
        })
        .expect("window");
    cx.run_until_parked();
    menu(command("IDM_EDIT_FUNCCALLTIP"), window, &workspace, cx);
    assert!(tip(&editor, cx).is_some(), "the tip shows");
    let bounds = editor
        .read_with(cx, |editor, _| editor.last_bounds().copied())
        .expect("the editor is laid out");
    // Past the end of the first row, which the selection holds whole.
    let inside = gpui::point(
        bounds.origin.x + bounds.size.width * 0.6,
        bounds.origin.y + gpui::px(4.),
    );
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(inside, gpui::MouseButton::Right, gpui::Modifiers::none());
    visual.simulate_mouse_up(inside, gpui::MouseButton::Right, gpui::Modifiers::none());
    visual.run_until_parked();
    let selected = editor.read_with(visual, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let range = editor.selections.newest_anchor().range();
        range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0
    });
    assert_eq!(selected, 0..text.len(), "the selection is kept");
    assert_eq!(tip(&editor, cx), None, "the right click closed the tip");
}

/// CFG-APPLY-1: `auto-completion` from `config.xml` drives typing (`AutoCompletion.cpp:1047-1084`):
/// `triggerFromNbChar` waits for that many characters, `autoCAction` 2 lists only the document's
/// words, and 0 lists nothing.
#[gpui::test]
async fn config_auto_completion_drives_typing(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "int fopen_count;\n", cx).await;
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            "escape",
            editor::actions::Cancel,
            Some("Editor"),
        )]);
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        assert!(preferences.change("auto-completion", Some("triggerFromNbChar"), "3"));
        assert!(preferences.change("auto-completion", Some("autoCAction"), "2"));
    });
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.simulate_input("f");
    cx.run_until_parked();
    let listed = editor.read_with(cx, |editor, _| words(editor));
    assert!(listed.is_empty(), "one character opens nothing: {listed:?}");
    cx.simulate_input("o");
    cx.run_until_parked();
    let listed = editor.read_with(cx, |editor, _| words(editor));
    assert!(listed.is_empty(), "two open nothing: {listed:?}");
    cx.simulate_input("p");
    cx.run_until_parked();
    let listed = editor.read_with(cx, |editor, _| words(editor));
    assert_eq!(
        listed,
        vec!["fopen_count".to_owned()],
        "the document's words only"
    );
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        assert!(preferences.change("auto-completion", Some("autoCAction"), "0"));
    });
    cx.simulate_input("e");
    cx.run_until_parked();
    let listed = editor.read_with(cx, |editor, _| words(editor));
    assert!(listed.is_empty(), "autoCAction 0 lists nothing: {listed:?}");
}

/// The editor's text with `|` at the caret.
fn with_caret(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    editor.update(cx, |editor, cx| {
        let mut text = editor.text(cx);
        text.insert(caret(editor, cx), '|');
        text
    })
}

/// Auto-insert (EDIT-PAIR-1): Notepad++ ships every pair off, so typing a bracket or a quote
/// inserts only it, and Zed's own closing is off. With `parentheses` on, `(` closes and `)`
/// steps over (`insertMatchedChars`, `AutoCompletion.cpp:891-901`, `:994-1031`); with
/// `htmlXmlTag` on, `>` closes an HTML tag (`:984-992`).
#[gpui::test]
async fn auto_insert_follows_config_xml(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "", cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.simulate_input("(\"'[{");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "(\"'[{|", "every pair off");
    editor.update_in(cx, |editor, window, cx| {
        editor.set_text("", window, cx);
    });
    cx.update(|_, cx| {
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        assert!(preferences.change("auto-insert", Some("parentheses"), "yes"));
    });
    cx.simulate_input("(");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "(|)");
    cx.simulate_input("a)");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "(a)|");
    cx.simulate_input("[");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "(a)[|", "brackets stay off");
    let playing = cx.update(|_, cx| super::PlayingMacro::start(cx));
    cx.simulate_input("(");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "(a)[(|", "not while a macro plays");
    drop(playing);
    cx.simulate_input("(");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "(a)[((|)");
}

#[gpui::test]
async fn auto_insert_closes_an_html_tag(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.html", "<div", cx).await;
    cx.update(|cx| {
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        assert!(preferences.change("auto-insert", Some("htmlXmlTag"), "yes"));
    });
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.simulate_input(">");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "<div>|</div>");
}

/// `insertSelectedItemUseENTER` and `_TAB` off: the key closes the list and types a new line or
/// a tab (`NppNotification.cpp:630-646`); on, it inserts the selection. `funcParams` off: `(`
/// shows no tip (`AutoCompletion.cpp:1056`).
#[gpui::test]
async fn list_keys_and_hints_follow_config_xml(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "", cx).await;
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("enter", editor::actions::Newline, Some("Editor")),
            KeyBinding::new("tab", editor::actions::Tab, Some("Editor")),
            KeyBinding::new(
                "enter",
                editor::actions::ConfirmCompletion { item_ix: None },
                Some("Editor && showing_completions"),
            ),
            KeyBinding::new(
                "tab",
                editor::actions::ComposeCompletion::default(),
                Some("Editor && showing_completions"),
            ),
        ]);
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        assert!(preferences.change("auto-completion", Some("insertSelectedItemUseENTER"), "no"));
        assert!(preferences.change("auto-completion", Some("insertSelectedItemUseTAB"), "no"));
        assert!(preferences.change("auto-completion", Some("funcParams"), "no"));
    });
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let text = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, cx| editor.text(cx));
    cx.simulate_input("fop");
    cx.run_until_parked();
    assert!(
        !editor.read_with(cx, |editor, _| words(editor)).is_empty(),
        "a list"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text(cx), "fop\n", "Enter types a new line");
    assert!(
        editor.read_with(cx, |editor, _| words(editor)).is_empty(),
        "the list closed"
    );
    cx.simulate_input("fop");
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert_eq!(text(cx), "fop\nfop\t", "Tab types a tab");
    cx.simulate_input("fopen(");
    cx.run_until_parked();
    let shown = cx.update(|_, cx| state(editor.entity_id(), cx).borrow().shown.is_some());
    assert!(!shown, "no tip on (");
    cx.update(|_, cx| {
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        assert!(preferences.change("auto-completion", Some("insertSelectedItemUseENTER"), "yes"));
    });
    cx.simulate_input("\nfop");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        text(cx).ends_with("\nfopen"),
        "Enter inserts: {:?}",
        text(cx)
    );
}

/// VIEW-LARGE-1 (`allowAutoCompletion`, `NppNotification.cpp:213-219`): in a large document
/// typing neither closes a pair, opens the list nor shows a call tip, until
/// `largeFileRestriction` allows auto-completion.
#[gpui::test]
async fn a_large_document_completes_nothing_while_typing(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "int fopen_count;\n", cx).await;
    let buffer = editor
        .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
        .expect("one buffer");
    let documents = cx
        .update(|cx| crate::documents::global(cx))
        .expect("documents");
    documents.make_large(buffer.entity_id());
    let set = |attr: &str, raw: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change(
                if attr == "parentheses" {
                    "auto-insert"
                } else {
                    "largeFileRestriction"
                },
                Some(attr),
                raw
            ));
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
    };
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set("parentheses", "yes", cx);
    cx.simulate_input("fop");
    cx.run_until_parked();
    assert!(listed_in(&editor, cx).is_empty(), "no list");
    cx.simulate_input("en(");
    cx.run_until_parked();
    assert!(with_caret(&editor, cx).ends_with("fopen(|"), "no closing");
    let shown = cx.update(|_, cx| state(editor.entity_id(), cx).borrow().shown.is_some());
    assert!(!shown, "no tip");
    set("allowAutoCompletion", "yes", cx);
    cx.simulate_input("(");
    cx.run_until_parked();
    assert!(
        with_caret(&editor, cx).ends_with("fopen((|)"),
        "allowed: closed"
    );
}

fn listed_in(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
    editor.read_with(cx, |editor, _| words(editor))
}

fn advanced_indent(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("enter", editor::actions::Newline, Some("Editor")),
            KeyBinding::new("cmd-z", editor::actions::Undo, Some("Editor")),
            KeyBinding::new("backspace", editor::actions::Backspace, Some("Editor")),
        ]);
        assert!(cx.global_mut::<crate::preferences::Preferences>().change(
            "MaintainIndent",
            None,
            "2"
        ));
        crate::preferences::apply(cx);
    });
}

#[gpui::test]
async fn advanced_c_indent_edits_caret_and_undo(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "\t{\n      ", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    cx.simulate_input("}");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "\t{\n\t}|");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n      }|");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n      |");

    cx.simulate_input("{");
    cx.run_until_parked();
    assert_eq!(with_caret(&editor, cx), "\t{\n\t\t{|");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n      {|");

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(2)..MultiBufferOffset(2)]);
            });
        });
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "\t{\n\t\t|\n      {");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n|\n      {");

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let first = MultiBufferOffset(2);
            let newest = MultiBufferOffset(editor.text(cx).len());
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([first..first, newest..newest]);
            });
        });
    });
    cx.simulate_keystrokes("enter");
    // The first notification adds four columns after the brace. The moved caret
    // makes the second read indentation bytes, so it copies the six prior columns.
    assert_eq!(with_caret(&editor, cx), "\t{\n\t  \n\n      {\n\t  |");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n\n      {|");
}

#[gpui::test]
async fn advanced_c_multi_caret_indent_uses_main_line_and_undo_group(cx: &mut TestAppContext) {
    let original = "    if (a)\nif (a)";
    let (_folder, window, _, editor) = editing("x.c", original, cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                // Make the upper caret main. Its previous line has four extra columns.
                s.select_ranges([17, 10].map(|at| MultiBufferOffset(at)..MultiBufferOffset(at)));
            });
        });
    });
    let state = |cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let carets = editor
                .selections
                .all::<MultiBufferOffset>(&display)
                .into_iter()
                .map(|selection| (selection.start.0, selection.end.0))
                .collect::<Vec<_>>();
            (editor.text(cx), carets, caret(editor, cx))
        })
    };

    cx.simulate_keystrokes("enter");
    assert_eq!(
        state(cx),
        (
            "    if (a)\n\t\t\nif (a)\n\t\t".into(),
            vec![(13, 13), (23, 23)],
            13
        )
    );
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), (original.into(), vec![(10, 10), (17, 17)], 10));
}

#[gpui::test]
async fn advanced_python_indent_styles_before_paint_and_skips_macros(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.py", "if x", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.simulate_input(":");
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "if x:\n    |");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "if x:\n|");

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(5)..MultiBufferOffset(5)]);
            });
        });
    });
    // Both forms playback accepts: SCI_NEWLINE and the recorded SCI_REPLACESEL.
    let playing = cx.update(|_, cx| super::PlayingMacro::start(cx));
    for action in [
        Box::new(editor::actions::Newline) as Box<dyn gpui::Action>,
        Box::new(editor::actions::HandleInput("\n".into())),
    ] {
        cx.update(|window, cx| {
            editor
                .read(cx)
                .focus_handle(cx)
                .dispatch_action(action.as_ref(), window, cx);
        });
    }
    assert_eq!(with_caret(&editor, cx), "if x:\n\n|\n");
    drop(playing);
}

#[gpui::test]
async fn advanced_c_brace_pair_undo_follows_selection_group(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "\t{x}", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let select = |cx: &mut VisualTestContext, start, end| {
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(start)..MultiBufferOffset(end)]);
                });
            });
        });
    };

    select(cx, 2, 3);
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "\t{\n\t\t|\n\t}");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{x|}");

    cx.simulate_keystrokes("backspace");
    assert_eq!(with_caret(&editor, cx), "\t{|}");
    cx.update(|_, cx| editor.update(cx, |editor, cx| editor.finalize_last_transaction(cx)));
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "\t{\n\t\t|\n\t}");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n|\n\t}");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{\n|\n}");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{|}");

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([0, 2].map(|at| MultiBufferOffset(at)..MultiBufferOffset(at)));
            });
        });
    });
    cx.simulate_keystrokes("enter");
    // After the split, the second notification sees one caret, past the inner
    // indent. It copies the brace line's four columns into the inner line.
    assert_eq!(with_caret(&editor, cx), "\n\t{\n\t|\n\t}");
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.selections.count()),
        1
    );
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(&editor, cx), "\t{|}");
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.selections.count()),
        2
    );
}

fn select_carets(editor: &Entity<Editor>, at: &[usize], cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges(
                    at.iter()
                        .map(|&at| MultiBufferOffset(at)..MultiBufferOffset(at)),
                );
            });
        });
    });
}

#[gpui::test]
async fn multi_caret_enter_after_brace_reruns_per_caret(cx: &mut TestAppContext) {
    // The first pass adds a tab on both caret lines after reading '{'. The second
    // reads an indent byte, so it copies the previous line's four columns.
    let (_folder, window, _, editor) = editing("x.c", "\ta{\n\tb{", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    select_carets(&editor, &[3, 7], cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.text(cx)),
        "\ta{\n\t\n\tb{\n\t"
    );
}

#[gpui::test]
async fn multi_caret_enter_rereads_reindented_condition(cx: &mut TestAppContext) {
    // Run 1: line 1 `if (b)` is a condition, 0 + 4 on both lines. Run 2: it now has 4, so 8.
    let (_folder, window, _, editor) = editing("x.c", "xif (b)y", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    select_carets(&editor, &[1, 7], cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.text(cx)),
        "x\n\t\tif (b)\n\t\ty"
    );
}

#[gpui::test]
async fn plain_text_enter_copies_indent_in_advanced_mode(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.txt", "  a", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "  a\n  |");
}

#[gpui::test]
async fn enter_without_document_language_copies_indent_in_advanced_mode(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "  {", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.update(|_, cx| {
        let buffer = singleton(editor.read(cx), cx)
            .expect("singleton")
            .entity_id();
        crate::documents::global(cx)
            .expect("documents")
            .trashed(buffer);
        assert!(crate::highlight::document_language(buffer, cx).is_none());
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "  {\n  |");
}

#[gpui::test]
async fn crlf_c_condition_enter(cx: &mut TestAppContext) {
    let (_folder, path) = file("x.c", "\tif (a)\r\n\tb;");
    let (window, _, editor) = window_with(path, cx).await;
    cx.run_until_parked();
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    select_carets(&editor, &[7], cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "\tif (a)\n\t\t|\n\tb;");
    // The line after the condition's body dedents (Notepad_plus.cpp:3944-3947).
    cx.simulate_input("x;");
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "\tif (a)\n\t\tx;\n\t|\n\tb;");
}

#[gpui::test]
async fn read_only_enter_changes_nothing(cx: &mut TestAppContext) {
    let (_folder, window, _, editor) = editing("x.c", "\t{", cx).await;
    advanced_indent(cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    editor.update(cx, |editor, _| editor.set_read_only(true));
    cx.simulate_keystrokes("enter");
    assert_eq!(with_caret(&editor, cx), "\t{|");
}
