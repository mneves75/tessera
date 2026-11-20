//! The editor's context menu, built from `contextMenu.xml` in the settings folder
//! (EDIT-CTX-1, docs/spec/06-commands.md; `npp_core::formats::context_menu`). Each command it
//! shows carries the menu bar's `NppCommand`, so it goes through the command funnel and macro
//! recording captures it (MACRO-REC-1), where Zed's own context menu dispatched Zed's actions.
//!
//! As in Notepad++, the file is read once at start-up (`Parameters.cpp:1730-1754`); a missing one
//! is written first with Notepad++'s built-in content, and Settings > Edit Popup ContextMenu
//! opens it and says a restart applies it (`NppCommands.cpp:3521-3533`).

use std::path::{Path, PathBuf};

use editor::{Editor, MultiBufferOffset};
use gpui::{App, Context, Entity, Focusable as _, Window};
use npp_core::formats::MAX_FILE_BYTES;
use npp_core::formats::context_menu::{self, Node};
use safe_save::settings::Root;
use ui::ContextMenu;

use crate::menus::{Coverage, NppCommand};

/// The file's name in the settings folder (`CONTEXTMENUXML_FILENAME`, `Parameters.cpp:651`).
pub const CONTEXT_MENU: &str = "contextMenu.xml";

/// The laid-out menu; `None` when the file could not be read or parsed, which leaves the editor
/// with no context menu (`_pXmlContextMenuDoc` null, `Parameters.cpp:1748-1754`).
struct EditorMenu(Option<Vec<Node>>);

impl gpui::Global for EditorMenu {}

/// Writes Notepad++'s built-in `contextMenu.xml` through `root` when the folder has none
/// (`generateXmlFromScratch(_contextMenuPath, CONTEXTMENU_XML_CONTENT)`).
pub fn ensure_file(root: &Root) -> safe_save::settings::Result<()> {
    match root.read(Path::new(CONTEXT_MENU), MAX_FILE_BYTES) {
        Err(error) if error.is_not_found() => root.write(
            Path::new(CONTEXT_MENU),
            context_menu::DEFAULT_XML.as_bytes(),
        ),
        Err(error) => Err(error),
        Ok(_) => Ok(()),
    }
}

/// Reads the file from the settings folder the themes opened (the built-in content with no
/// folder) and gives every full editor made from now on the menu.
pub fn init(cx: &mut App) {
    let bytes = match &cx.global::<crate::themes::Themes>().root {
        Some(root) => {
            if let Err(error) = ensure_file(root) {
                log::error!("{error}");
            }
            root.read(Path::new(CONTEXT_MENU), MAX_FILE_BYTES).ok()
        }
        None => Some(context_menu::DEFAULT_XML.as_bytes().to_vec()),
    };
    let nodes = bytes.and_then(|bytes| load(&bytes, cx));
    cx.set_global(EditorMenu(nodes));
    cx.observe_new(|editor: &mut Editor, _, _: &mut Context<Editor>| {
        if editor.mode().is_full() {
            editor.set_custom_context_menu(build);
        }
    })
    .detach();
}

/// The menu `bytes` lay out, with the loaded translation's folder and command names.
fn load(bytes: &[u8], cx: &App) -> Option<Vec<Node>> {
    let translation = cx
        .try_global::<crate::localization::Localization>()
        .and_then(crate::localization::Localization::translation);
    let translate = |id: &str, default: &str| {
        translation
            .and_then(|lang| lang.misc(id))
            .map_or_else(|| default.to_owned(), str::to_owned)
    };
    let items = context_menu::parse(bytes, translate).ok().flatten()?;
    // `Notepad_plus.cpp:735-745`: an unnamed item takes the (translated) menu bar's name.
    Some(context_menu::layout(&items, |id| {
        translation
            .and_then(|lang| lang.command(id))
            .map(|name| crate::menus::rename_app(&npp_core::formats::native_lang::plain(name)))
            .unwrap_or_else(|| crate::menus::label(context_menu::menu_label(id)).to_owned())
    }))
}

/// The settings folder's `contextMenu.xml`, written first when missing; None without a folder.
pub fn path(cx: &App) -> Option<PathBuf> {
    let root = cx.global::<crate::themes::Themes>().root.as_ref()?;
    if let Err(error) = ensure_file(root) {
        log::error!("{error}");
    }
    Some(root.path().join(CONTEXT_MENU))
}

/// The menu for a right click at `point`. As Scintilla's right button does, a click outside the
/// selections puts the caret there first (`Editor::RightButtonDownWithModifiers`).
fn build(
    editor: &mut Editor,
    point: editor::DisplayPoint,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Entity<ContextMenu>> {
    let nodes = cx.try_global::<EditorMenu>()?.0.clone()?;
    let snapshot = editor.display_snapshot(cx);
    let clicked = point.to_offset(&snapshot, text::Bias::Left);
    let inside = editor
        .selections
        .all::<MultiBufferOffset>(&snapshot)
        .iter()
        .any(|s| s.start != s.end && s.start <= clicked && clicked <= s.end);
    if !inside && !crate::preferences::right_click_keeps_selection(cx) {
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select_ranges([clicked..clicked])
        });
    }
    let focus = editor.focus_handle(cx);
    Some(ContextMenu::build(window, cx, move |menu, _, _| {
        add(menu.context(focus.clone()), &nodes)
    }))
}

fn add(mut menu: ContextMenu, nodes: &[Node]) -> ContextMenu {
    for node in nodes {
        menu = match node {
            Node::Separator => menu.separator(),
            Node::Command { id, name } => match command(*id) {
                // A command the menu bar shows disabled is disabled here too (`ContextMenu.cpp:93-104`).
                Some(command) => menu.action_disabled_when(
                    crate::menus::coverage(command) == Coverage::Missing,
                    name.clone(),
                    Box::new(NppCommand { id: command }),
                ),
                None => menu.action_disabled_when(
                    true,
                    name.clone(),
                    Box::new(NppCommand {
                        id: npp_core::menu::CommandId {
                            name: "",
                            value: *id,
                        },
                    }),
                ),
            },
            Node::Folder { name, nodes } => {
                let nodes = nodes.clone();
                menu.submenu(name.clone(), move |menu, _, _| add(menu, &nodes))
            }
        };
    }
    menu
}

/// The menu bar's command with the value `id`.
fn command(id: u32) -> Option<npp_core::menu::CommandId> {
    npp_core::menu::commands()
        .into_iter()
        .find(|(_, _, command)| command.value == id)
        .map(|(_, _, command)| command)
}

#[cfg(test)]
mod tests {
    use editor::DisplayPoint;
    use gpui::{TestAppContext, VisualTestContext};
    use npp_core::macros::Step;

    use super::*;
    use crate::highlight::tests::{command, file, menu, window_with};

    /// The display point of the first line's `column`.
    fn at(editor: &mut Editor, column: u32, cx: &mut Context<Editor>) -> DisplayPoint {
        editor
            .display_snapshot(cx)
            .point_to_display_point(text::Point::new(0, column), text::Bias::Left)
    }

    /// MACRO-REC-1: a command chosen from the context menu built from contextMenu.xml goes
    /// through the funnel, so the recording captures it as a menu command step; a command the
    /// menu bar shows disabled is disabled here too.
    #[gpui::test]
    async fn a_context_menu_command_is_recorded(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "ab\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let xml = br#"<NotepadPlus><ScintillaContextMenu>
            <Item MenuEntryName="Edit" MenuItemName="UPPERCASE"/>
            </ScintillaContextMenu></NotepadPlus>"#;
        cx.update(|cx| {
            let nodes = load(xml, cx);
            cx.set_global(EditorMenu(nodes))
        });
        menu(
            command("IDM_MACRO_STARTRECORDINGMACRO"),
            window,
            &workspace,
            cx,
        );
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(2)])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        // The menu the editor deploys on a right click, its first item chosen.
        let context = editor
            .update_in(cx, |editor, window, cx| {
                let point = at(editor, 1, cx);
                build(editor, point, window, cx)
            })
            .expect("a menu");
        context.update_in(cx, |menu, window, cx| {
            menu.select_first(&Default::default(), window, cx);
            menu.confirm(&Default::default(), window, cx);
        });
        cx.run_until_parked();
        assert_eq!(editor.update(cx, |editor, cx| editor.text(cx)), "AB\n");
        assert_eq!(
            cx.update(|_, cx| crate::commands::recorded_steps(cx)),
            [Step::Command(command("IDM_EDIT_UPPERCASE").value)]
        );
    }

    /// EDIT-CTX-1: every editor's context menu is the file's, never Zed's own: with a file that
    /// cannot be read there is no menu at all (`_pXmlContextMenuDoc` null).
    #[gpui::test]
    async fn the_editor_menu_is_the_file_s_never_zed_s(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "ab\n");
        let (window, _workspace, editor) = window_with(path, cx).await;
        cx.update(|cx| cx.set_global(EditorMenu(None)));
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let shown = editor.update_in(cx, |editor, window, cx| {
            editor.open_context_menu(&editor::actions::OpenContextMenu, window, cx);
            editor.has_mouse_context_menu()
        });
        assert!(!shown, "Zed's own menu is not shown");
    }

    /// EDIT-CTX-1: a right click outside the selection puts the caret where it clicked, as
    /// Scintilla's right button does.
    #[gpui::test]
    async fn a_click_outside_the_selection_moves_the_caret(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "abc\n");
        let (window, _workspace, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor
            .update_in(cx, |editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(1)])
                });
                {
                    let point = at(editor, 2, cx);
                    build(editor, point, window, cx)
                }
            })
            .expect("a menu");
        let caret = editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let newest = editor.selections.newest::<MultiBufferOffset>(&snapshot);
            (newest.start.0, newest.end.0)
        });
        assert_eq!(caret, (2, 2));
    }

    /// EDIT-CTX-1: Settings > Edit Popup ContextMenu says a restart applies the file, then opens
    /// the settings folder's contextMenu.xml, written with Notepad++'s built-in content when the
    /// folder had none (`NppCommands.cpp:3521-3533`, `Parameters.cpp:1733-1746`).
    #[gpui::test]
    async fn edit_popup_context_menu_opens_the_file(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "x\n");
        let (window, workspace, _editor) = window_with(path, cx).await;
        menu(
            command("IDM_SETTING_EDITCONTEXTMENU"),
            window,
            &workspace,
            cx,
        );
        assert!(cx.has_pending_prompt(), "the notice");
        cx.simulate_prompt_answer("OK");
        let mut opened = None;
        for _ in 0..400 {
            cx.run_until_parked();
            opened = workspace.read_with(cx, |workspace, cx| {
                let editor = workspace.active_item_as::<Editor>(cx)?;
                let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                let file = buffer.read(cx).file()?.as_local()?.abs_path(cx);
                file.ends_with(CONTEXT_MENU).then_some(file)
            });
            if opened.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let opened = opened.expect("contextMenu.xml is the active document");
        assert_eq!(
            std::fs::read_to_string(opened).expect("read"),
            context_menu::DEFAULT_XML
        );
    }
}
