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
    // The Styler is not built (UDL-DLG-6): Keywords1 gets a colour as a file would give it, so
    // its runs differ from the default style and are painted.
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
