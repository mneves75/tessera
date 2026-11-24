use gpui::{Entity, TestAppContext, WindowHandle};
use npp_core::formats::langs::LangType;
use npp_core::udl::{self, UserLang};
use workspace::MultiWorkspace;

use super::{Flag, NAME_USED, Slot, UdlDialog};
use crate::highlight::tests::{buffer_of, command, documents, file, menu, painted, window_with};

type Window = WindowHandle<MultiWorkspace>;

/// The languages `userDefineLang.xml` in the settings folder holds now.
fn on_disk(cx: &mut TestAppContext) -> Vec<UserLang> {
    let folder = cx.update(|cx| cx.global::<crate::themes::Themes>().folder.clone());
    let bytes = std::fs::read(folder.join("userDefineLang.xml")).expect("written");
    udl::read(&bytes, 0).expect("a UDL file").langs
}

fn act(
    window: Window,
    dialog: &Entity<UdlDialog>,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut UdlDialog, &mut gpui::Window, &mut gpui::Context<UdlDialog>),
) {
    window
        .update(cx, |_, window, cx| {
            dialog.update(cx, |dialog, cx| f(dialog, window, cx))
        })
        .expect("window");
    cx.run_until_parked();
}

fn type_into(
    window: Window,
    dialog: &Entity<UdlDialog>,
    slot: Slot,
    text: &str,
    cx: &mut TestAppContext,
) {
    let editor = dialog
        .read_with(cx, |dialog, _| dialog.editor(slot))
        .expect("a field");
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.set_text(text, window, cx))
        })
        .expect("window");
    cx.run_until_parked();
}

fn keyword_runs(
    editor: &Entity<editor::Editor>,
    cx: &mut TestAppContext,
) -> Vec<std::ops::Range<usize>> {
    painted(editor, cx)
        .into_iter()
        .filter(|(_, style)| *style == 4)
        .map(|(range, _)| range)
        .collect()
}

/// UDL-DLG-1..6: Define your language opens the dialog on the unnamed language; Create new
/// writes the named language to `userDefineLang.xml` through the settings door; a keyword list
/// and Ignore case re-highlight a document in it at once and reach the file when the dialog
/// closes; Rename carries the document along; Save as copies; Export writes the one language to
/// the chosen file and Import brings it back; Remove drops the document to no UDL. Blank, taken
/// and over-long names are refused or cut as Notepad++'s name box does.
#[gpui::test]
async fn created_udl_is_written_and_lexes(cx: &mut TestAppContext) {
    let (folder, path) = file("notes.txt", "Alpha alpha\n");
    let (window, workspace, editor) = window_with(path, cx).await;
    menu(command("IDM_LANG_USER_DLG"), window, &workspace, cx);
    let dialog = workspace
        .read_with(cx, |workspace, cx| workspace.active_modal::<UdlDialog>(cx))
        .expect("the dialog opens");
    let shipped = dialog.read_with(cx, |dialog, _| dialog.names());
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.selected()), 0);

    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("", false, window, cx)
    });
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.names()),
        shipped,
        "a blank name adds nothing"
    );
    // Keywords1 gets a colour as a file would give it, so its runs differ from the default style
    // and are painted (the Styler's own test is below).
    dialog.update(cx, |dialog, _| dialog.unnamed.styles[4].fg = 0x00_00FF);
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("Foo", false, window, cx)
    });
    let names = dialog.read_with(cx, |dialog, _| dialog.names());
    assert_eq!(names[0], "Foo", "userDefineLang.xml's languages load first");
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.selected()), 1);
    assert_eq!(
        on_disk(cx)
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Foo"]
    );
    assert!(
        cx.update(|cx| crate::highlight::udl_names(cx))
            .contains(&"Foo".to_owned())
    );
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("Foo", false, window, cx)
    });
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.message().map(str::to_owned)),
        Some(NAME_USED.to_owned())
    );

    let buffer = buffer_of(&editor, cx);
    cx.update(|cx| crate::highlight::set_language(&buffer, LangType::User, "Foo", cx));
    cx.run_until_parked();
    type_into(window, &dialog, Slot::List(19), "alpha", cx);
    assert_eq!(keyword_runs(&editor, cx), vec![6..11], "case is kept");
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.toggle(Flag::IgnoreCase, cx)
    });
    assert_eq!(
        keyword_runs(&editor, cx),
        vec![0..5, 6..11],
        "Ignore case re-highlights"
    );
    type_into(window, &dialog, Slot::Comment(0), "//", cx);
    type_into(window, &dialog, Slot::Comment(3), "/*", cx);
    assert!(
        !on_disk(cx)[0].case_ignored,
        "edits are written when the dialog closes"
    );

    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.rename(&"B".repeat(80), window, cx)
    });
    let long = "B".repeat(63);
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.names())[0], long);
    assert_eq!(
        documents(cx).user_name(buffer.entity_id()),
        Some(long.clone())
    );
    let foo = &on_disk(cx)[0];
    assert_eq!(foo.name, long);
    assert!(foo.case_ignored);
    assert_eq!(foo.lists[19], "alpha");
    assert_eq!(foo.lists[0], "00// 01 02 03/* 04");

    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("Baz", true, window, cx)
    });
    let langs = on_disk(cx);
    assert_eq!(langs.len(), 2);
    assert_eq!(langs[1].name, "Baz");
    assert_eq!(
        langs[1].lists[19], "alpha",
        "Save as copies the language shown"
    );
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.selected()), 2);

    let out = folder.path().canonicalize().expect("real").join("baz.xml");
    let approved = safe_save::FileBinding::destination(&out);
    let export = dialog.update(cx, |dialog, cx| dialog.export(&out, approved, cx));
    export.await;
    cx.run_until_parked();
    let exported = udl::read(&std::fs::read(&out).expect("exported"), 0).expect("a UDL file");
    assert_eq!(exported.langs.len(), 1);
    assert_eq!(exported.langs[0].name, "Baz");

    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.remove(window, cx)
    });
    assert_eq!(on_disk(cx).len(), 1);
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.selected()), 1);
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.import(&out, window, cx)
    });
    assert_eq!(
        on_disk(cx)
            .iter()
            .map(|l| l.name.clone())
            .collect::<Vec<_>>(),
        [long.clone(), "Baz".to_owned()]
    );
    let not_udl = folder
        .path()
        .canonicalize()
        .expect("real")
        .join("plain.xml");
    std::fs::write(&not_udl, "<x/>").expect("write");
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.import(&not_udl, window, cx)
    });
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.message().map(str::to_owned))
            .as_deref(),
        Some("Failed to import.")
    );

    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.select(1, window, cx)
    });
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.remove(window, cx)
    });
    assert_eq!(
        documents(cx).user_name(buffer.entity_id()).as_deref(),
        Some(""),
        "the document loses the language"
    );
    assert_eq!(
        keyword_runs(&editor, cx),
        Vec::<std::ops::Range<usize>>::new()
    );
    assert_eq!(
        on_disk(cx)
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Baz"]
    );

    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.selected()),
        0,
        "the one before is selected"
    );
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.select(1, window, cx)
    });
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.toggle(Flag::FoldCompact, cx)
    });
    assert!(!on_disk(cx)[0].fold_compact);
    act(window, &dialog, cx, |dialog, _, cx| dialog.close(cx));
    assert!(on_disk(cx)[0].fold_compact, "closing writes the edits");
    assert!(
        workspace
            .read_with(cx, |workspace, cx| workspace.active_modal::<UdlDialog>(cx))
            .is_none()
    );
}

/// The highlight style `id` paints in `editor` now.
fn painted_style(
    editor: &Entity<editor::Editor>,
    id: u8,
    cx: &mut TestAppContext,
) -> Option<gpui::HighlightStyle> {
    editor.update(cx, |editor, cx| {
        editor
            .text_highlights(
                editor::HighlightKey::ConsoleAnsiHighlight(usize::from(id)),
                cx,
            )
            .map(|(style, _)| style)
    })
}

fn style_of(lang: &UserLang, id: u8) -> udl::Style {
    lang.styles
        .iter()
        .find(|style| style.id == id)
        .cloned()
        .expect("every style id")
}

/// UDL-DLG-6: a style row's Styler opens Notepad++'s Styler dialog on that style. Foreground and
/// background colour, Transparent, Bold, Italic, Underline, font name/size and the nesting boxes
/// edit the style at once and re-highlight the document in that language; Cancel puts the style
/// back; OK keeps it, and the dialog's close writes it to the UDL file through the settings door.
/// Nesting boxes are enabled only for the comment and delimiter styles
/// (`StylerDlg(..., SCE_USER_MASK_NESTING_NONE)` elsewhere).
#[gpui::test]
async fn styler_edits_a_style_and_rehighlights(cx: &mut TestAppContext) {
    use super::styler::{BOLD, ITALIC, NESTING_KEYWORD1, UNDERLINE};
    use crate::configurator::font_panel::FontChange;

    let (_folder, path) = file("notes.txt", "Alpha alpha\n");
    let (window, workspace, editor) = window_with(path, cx).await;
    menu(command("IDM_LANG_USER_DLG"), window, &workspace, cx);
    let dialog = workspace
        .read_with(cx, |workspace, cx| workspace.active_modal::<UdlDialog>(cx))
        .expect("the dialog opens");
    dialog.update(cx, |dialog, _| {
        // Through a Styler already (`startAtTheme` ran), so Foo's styles are its own.
        dialog.unnamed.unset = false;
        let keywords1 = &mut dialog.unnamed.styles[4];
        // A colour of its own, so its runs differ from the default style and are painted.
        keywords1.fg = 0x00_8000;
        keywords1.font_name = "Consolas".to_owned();
        keywords1.font_size = 12;
    });
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("Foo", false, window, cx)
    });
    let buffer = buffer_of(&editor, cx);
    cx.update(|cx| crate::highlight::set_language(&buffer, LangType::User, "Foo", cx));
    cx.run_until_parked();
    type_into(window, &dialog, Slot::List(19), "alpha", cx);
    assert_eq!(keyword_runs(&editor, cx), vec![6..11]);
    let before = painted_style(&editor, 4, cx).expect("Keywords1 is painted");

    // Cancel puts the style back (including font name and size) and repaints.
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.open_styler(4, window, cx)
    });
    let styler = dialog.read_with(cx, |dialog, cx| dialog.styler_state(cx));
    let styler = styler.expect("the Styler opens");
    assert!(styler.font_enabled, "font name and size are enabled");
    assert_eq!(styler.font_name, "Consolas");
    assert_eq!(styler.font_size, "12");
    assert_eq!(styler.enabled_nesters, 0, "Keywords1 nests nothing");
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.apply_styler_font_change(
            FontChange {
                family: Some("Menlo".to_owned()),
                points: Some(16),
                bold: None,
                italic: None,
            },
            cx,
        )
    });
    let preview = dialog
        .read_with(cx, |dialog, cx| dialog.styler_state(cx))
        .expect("styler open");
    assert_eq!(preview.font_name, "Menlo");
    assert_eq!(preview.font_size, "16");
    let fg = dialog
        .read_with(cx, |dialog, _| dialog.styler_field(true))
        .expect("the foreground field");
    window
        .update(cx, |_, window, cx| {
            fg.update(cx, |editor, cx| editor.set_text("0000AB", window, cx))
        })
        .expect("window");
    cx.run_until_parked();
    let blue: gpui::Hsla = gpui::rgb(0x0000AB).into();
    assert_eq!(
        painted_style(&editor, 4, cx).and_then(|s| s.color),
        Some(blue),
        "a colour repaints at once"
    );
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.toggle_nesting(NESTING_KEYWORD1, cx)
    });
    assert_eq!(
        style_of(&dialog.read_with(cx, |d, _| d.lang().clone()), 4).nesting,
        0,
        "a disabled nesting box does nothing"
    );
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.styler_cancel(cx)
    });
    assert!(dialog.read_with(cx, |dialog, cx| dialog.styler_state(cx).is_none()));
    assert_eq!(
        painted_style(&editor, 4, cx),
        Some(before),
        "Cancel restores"
    );
    let reverted = style_of(&dialog.read_with(cx, |d, _| d.lang().clone()), 4);
    assert_eq!(reverted.font_name, "Consolas", "Cancel restores font name");
    assert_eq!(reverted.font_size, 12, "Cancel restores font size");

    // OK keeps the edits (including font name and size); closing the dialog writes them.
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.open_styler(4, window, cx)
    });
    let fg = dialog
        .read_with(cx, |dialog, _| dialog.styler_field(true))
        .expect("the foreground field");
    window
        .update(cx, |_, window, cx| {
            fg.update(cx, |editor, cx| editor.set_text("0000AB", window, cx))
        })
        .expect("window");
    cx.run_until_parked();
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.apply_styler_font_change(
            FontChange {
                family: Some("Geist Mono SemiBold".to_owned()),
                points: None,
                bold: None,
                italic: None,
            },
            cx,
        );
        // Index 10 in FONT_SIZES is "16".
        dialog.set_styler_font_size(10, cx);
    });
    for bit in [BOLD, ITALIC, UNDERLINE] {
        act(window, &dialog, cx, |dialog, _, cx| {
            dialog.toggle_font_style(bit, cx)
        });
    }
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.toggle_transparent(false, cx)
    });
    let painted = painted_style(&editor, 4, cx).expect("painted");
    assert_eq!(painted.color, Some(blue));
    assert_eq!(painted.font_weight, Some(gpui::FontWeight::BOLD));
    assert_eq!(painted.font_style, Some(gpui::FontStyle::Italic));
    assert!(painted.underline.is_some(), "underlined");
    act(window, &dialog, cx, |dialog, _, cx| dialog.styler_ok(cx));
    assert!(dialog.read_with(cx, |dialog, cx| dialog.styler_state(cx).is_none()));

    // A delimiter style nests.
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.open_styler(16, window, cx)
    });
    let styler = dialog
        .read_with(cx, |dialog, cx| dialog.styler_state(cx))
        .expect("the Styler opens");
    assert_eq!(
        styler.enabled_nesters, -1,
        "Delimiter 1 may nest every kind"
    );
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.toggle_nesting(NESTING_KEYWORD1, cx)
    });
    act(window, &dialog, cx, |dialog, _, cx| dialog.styler_ok(cx));

    act(window, &dialog, cx, |dialog, _, cx| dialog.close(cx));
    let foo = on_disk(cx).into_iter().next().expect("Foo");
    let keywords1 = style_of(&foo, 4);
    assert_eq!(keywords1.fg, 0x00_00AB);
    assert_eq!(keywords1.font_style, BOLD | ITALIC | UNDERLINE);
    assert_eq!(keywords1.color_style, 1, "the background is transparent");
    assert_eq!(
        keywords1.font_name, "Geist Mono SemiBold",
        "edited font name is saved"
    );
    assert_eq!(keywords1.font_size, 16, "edited font size is saved");
    assert_eq!(style_of(&foo, 16).nesting, NESTING_KEYWORD1);
}

/// UDL-DLG-6: the first Styler on a language never loaded from a file (`_isUnset`) sets every style
/// to the theme's Default Style colours with a transparent background, and Cancel goes back to
/// those (`UserDefineDialog.cpp:1837-1844`, `startAtTheme`, `Parameters.cpp:9573-9595`); the
/// language is then set, so a later Styler keeps its edits. A language created from the unnamed
/// one copies `_isUnset` (`addUserLangToEnd`, `Parameters.cpp:5108-5115`); one read from a file
/// is set (`:4402`).
#[gpui::test]
async fn first_styler_starts_at_the_theme(cx: &mut TestAppContext) {
    use npp_core::formats::stylers::Colour;
    let (_folder, path) = file("notes.txt", "Alpha alpha\n");
    let (window, workspace, _editor) = window_with(path, cx).await;
    let mut defaults = crate::highlight::Defaults::shipped();
    let default = defaults
        .light
        .widgets
        .iter_mut()
        .find(|style| style.name == "Default Style")
        .expect("Default Style");
    default.fg = Colour::from_attribute("112233");
    default.bg = Colour::from_attribute("445566");
    cx.update(|cx| {
        *theme::SystemAppearance::global_mut(cx) =
            theme::SystemAppearance(theme::Appearance::Light);
        crate::highlight::set_styles(defaults, cx)
    });
    cx.run_until_parked();
    menu(command("IDM_LANG_USER_DLG"), window, &workspace, cx);
    let dialog = workspace
        .read_with(cx, |workspace, cx| workspace.active_modal::<UdlDialog>(cx))
        .expect("the dialog opens");
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("Fresh", false, window, cx)
    });
    assert!(dialog.read_with(cx, |dialog, _| dialog.lang().unset));
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.open_styler(4, window, cx)
    });
    let lang = dialog.read_with(cx, |dialog, _| dialog.lang().clone());
    assert!(!lang.unset, "set once a Styler opened");
    for style in &lang.styles {
        assert_eq!(
            (style.fg, style.bg, style.color_style),
            (0x11_2233, 0x44_5566, 1),
            "style {} starts at the theme",
            style.id
        );
    }
    act(window, &dialog, cx, |dialog, _, cx| {
        dialog.styler_cancel(cx)
    });
    let lang = dialog.read_with(cx, |dialog, _| dialog.lang().clone());
    assert_eq!(style_of(&lang, 4).fg, 0x11_2233, "Cancel keeps the theme");

    // Set now: an edit stays through the next Styler.
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.open_styler(4, window, cx)
    });
    let fg = dialog
        .read_with(cx, |dialog, _| dialog.styler_field(true))
        .expect("the foreground field");
    window
        .update(cx, |_, window, cx| {
            fg.update(cx, |editor, cx| editor.set_text("0000AB", window, cx))
        })
        .expect("window");
    cx.run_until_parked();
    act(window, &dialog, cx, |dialog, _, cx| dialog.styler_ok(cx));
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.open_styler(5, window, cx)
    });
    let lang = dialog.read_with(cx, |dialog, _| dialog.lang().clone());
    assert_eq!(style_of(&lang, 4).fg, 0x00_00AB);
    act(window, &dialog, cx, |dialog, _, cx| dialog.styler_ok(cx));
    act(window, &dialog, cx, |dialog, _, cx| dialog.close(cx));
    assert!(
        on_disk(cx).iter().all(|lang| !lang.unset),
        "a language read from a file is set"
    );
}

/// FILE-DIR-1: Import and Export start in the open and save folder (`UserDefineDialog.cpp:
/// 1410-1412`, `:1467-1470`, `CustomFileDialog`s with no folder of their own).
#[gpui::test]
async fn import_and_export_start_in_the_open_save_dir_folder(cx: &mut TestAppContext) {
    let (_folder, path) = file("notes.txt", "Alpha\n");
    let (window, workspace, _) = window_with(path, cx).await;
    let default = tempfile::tempdir().expect("folder");
    let default = default.path().canonicalize().expect("canonical");
    cx.update(|cx| {
        let preferences = cx.global_mut::<crate::preferences::Preferences>();
        preferences.change("openSaveDir", Some("value"), "2");
        preferences.change(
            "openSaveDir",
            Some("defaultDirPath"),
            &default.to_string_lossy(),
        );
    });
    menu(command("IDM_LANG_USER_DLG"), window, &workspace, cx);
    let dialog = workspace
        .read_with(cx, |workspace, cx| workspace.active_modal::<UdlDialog>(cx))
        .expect("the dialog opens");
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.pick_import(window, cx)
    });
    let started = cx.update(|cx| {
        cx.try_global::<crate::commands::file::PanelFolder>()
            .map(|folder| folder.0.clone())
    });
    assert_eq!(started, Some(default.clone()), "Import");
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();

    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.add("Foo", false, window, cx)
    });
    act(window, &dialog, cx, |dialog, window, cx| {
        dialog.pick_export(window, cx)
    });
    let seen = std::rc::Rc::new(std::cell::RefCell::new(std::path::PathBuf::new()));
    let into = seen.clone();
    cx.simulate_new_path_selection(move |folder| {
        *into.borrow_mut() = folder.to_path_buf();
        None
    });
    cx.run_until_parked();
    assert_eq!(seen.take(), default, "Export");
}
