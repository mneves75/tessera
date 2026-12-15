//! The editor's context menu, built from `contextMenu.xml` in the settings folder
//! (EDIT-CTX-1, docs/spec/06-commands.md; `npp_core::formats::context_menu`). Each command it
//! shows carries the menu bar's `NppCommand`, so it goes through the command funnel and macro
//! recording captures it (MACRO-REC-1), where Zed's own context menu dispatched Zed's actions.
//!
//! As in Notepad++, the file is read once at start-up (`Parameters.cpp:1730-1754`); a missing one
//! is written first with Notepad++'s built-in content, and Settings > Edit Popup ContextMenu
//! opens it and says a restart applies it (`NppCommands.cpp:3521-3533`).
//!
//! The tab's menu (VIEW-TABCM-1) is `tabContextMenu.xml`'s, read once at start-up and never
//! written (`Parameters.cpp:1757-1769`), or Notepad++'s built-in one when the file gives no item
//! (`NppNotification.cpp:1104-1151`). A right click on a tab makes it the active one first
//! (`TabBar.cpp:894`), so its commands act on that tab's document.

use std::path::{Path, PathBuf};

use editor::{Editor, MultiBufferOffset};
use gpui::{App, Context, Entity, FocusHandle, Focusable as _, Window};
use npp_core::formats::MAX_FILE_BYTES;
use npp_core::formats::context_menu::{self, Node};
use safe_save::settings::Root;
use ui::ContextMenu;

use crate::menus::{Coverage, NppCommand};

/// The file's name in the settings folder (`CONTEXTMENUXML_FILENAME`, `Parameters.cpp:651`).
pub const CONTEXT_MENU: &str = "contextMenu.xml";

/// The tab menu's file in the settings folder (`Parameters.cpp:1760-1761`).
pub const TAB_CONTEXT_MENU: &str = "tabContextMenu.xml";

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
    let nodes = bytes.and_then(|bytes| load(&bytes, context_menu::EDITOR_ROOT, cx));
    cx.set_global(EditorMenu(nodes));
    let tab = cx
        .global::<crate::themes::Themes>()
        .root
        .as_ref()
        .and_then(|root| root.read(Path::new(TAB_CONTEXT_MENU), MAX_FILE_BYTES).ok());
    set_tab_menu(tab.as_deref(), cx);
    cx.observe_new(|editor: &mut Editor, _, _: &mut Context<Editor>| {
        if editor.mode().is_full() {
            editor.set_custom_context_menu(build);
        }
    })
    .detach();
}

/// Gives every tab the menu `bytes` (a `tabContextMenu.xml`) lay out, or Notepad++'s built-in
/// one when they give no item: no file, one that does not parse, or no `<TabContextMenu>` item
/// (`hasCustomTabContextMenu`, `Parameters.h:1632`).
fn set_tab_menu(bytes: Option<&[u8]>, cx: &mut App) {
    let nodes = bytes
        .and_then(|bytes| load(bytes, context_menu::TAB_ROOT, cx))
        .filter(|nodes| !nodes.is_empty())
        .unwrap_or_else(|| {
            context_menu::layout(&context_menu::default_tab_items(), |_| String::new())
        });
    let nodes = std::rc::Rc::new(nodes);
    cx.set_global(workspace::TabMenu(std::rc::Rc::new(
        move |pane, ix, window, cx| {
            let focus = pane.update(cx, |pane, cx| {
                // Not focused: the menu takes the focus, and gives it back to the editor when it closes.
                pane.activate_item(ix, true, false, window, cx);
                pane.items().nth(ix).map(|item| item.item_focus_handle(cx))
            });
            let document = tab_document(&pane, ix, cx);
            let nodes = nodes.clone();
            ContextMenu::build(window, cx, move |menu, _, _| match &focus {
                Some(focus) => add_tab(menu.context(focus.clone()), &nodes, &document, focus),
                None => add(menu, &nodes),
            })
        },
    )));
}

/// What the tab menu's states read of the document of the tab at `ix`
/// (`NppNotification.cpp:1178-1244`).
fn tab_document(pane: &Entity<workspace::Pane>, ix: usize, cx: &App) -> context_menu::TabDocument {
    let pane = pane.read(cx);
    let Some(item) = pane.items().nth(ix) else {
        return context_menu::TabDocument::default();
    };
    let buffer = item
        .act_as::<Editor>(cx)
        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
    let file = buffer
        .as_ref()
        .and_then(|buffer| buffer.read(cx).file().cloned());
    context_menu::TabDocument {
        dirty: item.is_dirty(cx),
        read_only: buffer
            .as_ref()
            .is_some_and(|buffer| buffer.read(cx).capability() != language::Capability::ReadWrite),
        exists: file
            .as_ref()
            .is_some_and(|file| matches!(file.disk_state(), language::DiskState::Present { .. })),
        untitled: file.is_none(),
        monitored: buffer
            .as_ref()
            .is_some_and(|buffer| crate::commands::monitored(buffer.entity_id(), cx)),
        pinned: ix < pane.pinned_count(),
        pin_button: crate::commands::tab_colours::look(cx).pin_button,
    }
}

/// The tab menu's `nodes`, each command greyed, checked or renamed for `document`
/// (`NppNotification.cpp:1178-1244`); a chosen one runs on the tab's item, which has `focus`.
fn add_tab(
    mut menu: ContextMenu,
    nodes: &[Node],
    document: &context_menu::TabDocument,
    focus: &FocusHandle,
) -> ContextMenu {
    for node in nodes {
        menu = match node {
            Node::Separator => menu.separator(),
            Node::Command { id, name } => {
                let (name_id, action, missing): (&str, Box<dyn gpui::Action>, bool) =
                    if *id == context_menu::IDM_PINTAB {
                        ("IDM_PINTAB", Box::new(workspace::pane::TogglePinTab), false)
                    } else {
                        match command(*id) {
                            Some(command) => (
                                command.name,
                                Box::new(NppCommand { id: command }),
                                crate::menus::coverage(command) == Coverage::Missing,
                            ),
                            None => (
                                "",
                                Box::new(NppCommand {
                                    id: npp_core::menu::CommandId {
                                        name: "",
                                        value: *id,
                                    },
                                }),
                                true,
                            ),
                        }
                    };
                let state = context_menu::tab_item_state(name_id, document);
                let label = state
                    .label
                    .map_or_else(|| name.clone(), |label| label.to_owned());
                let focus = focus.clone();
                let run = action.boxed_clone();
                let mut entry = ui::ContextMenuEntry::new(label)
                    .action(action)
                    .disabled(missing || state.disabled)
                    .handler(move |window, cx| {
                        window.focus(&focus, cx);
                        window.dispatch_action(run.boxed_clone(), cx);
                    });
                if let Some(checked) = state.checked {
                    entry = entry.toggleable(ui::IconPosition::Start, checked);
                }
                menu.item(entry)
            }
            Node::Folder { name, nodes } => {
                let nodes = nodes.clone();
                let document = *document;
                let focus = focus.clone();
                menu.submenu(name.clone(), move |menu, _, _| {
                    add_tab(menu, &nodes, &document, &focus)
                })
            }
        };
    }
    menu
}

/// The menu `bytes` lay out from `root`, with the loaded translation's folder and command names.
fn load(bytes: &[u8], root: &str, cx: &App) -> Option<Vec<Node>> {
    let translation = cx
        .try_global::<crate::localization::Localization>()
        .and_then(crate::localization::Localization::translation);
    let translate = |id: &str, default: &str| {
        translation
            .and_then(|lang| lang.misc(id))
            .map_or_else(|| default.to_owned(), str::to_owned)
    };
    let items = context_menu::parse(bytes, root, translate).ok().flatten()?;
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
            let nodes = load(xml, context_menu::EDITOR_ROOT, cx);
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

    /// VIEW-TABCM-1: a right click on a tab makes it the active one and opens Notepad++'s tab
    /// menu, built in when there is no `tabContextMenu.xml` and the file's when it has items;
    /// a chosen command acts on that tab's document.
    #[gpui::test]
    async fn tab_menu_follows_tab_context_menu_xml(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "ab\n");
        let (window, workspace, _editor) = window_with(path.clone(), cx).await;
        let second = path.with_file_name("b.txt");
        std::fs::write(&second, "cd\n").expect("write");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(second, Default::default(), window, cx)
            })
            .await
            .expect("opens");
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        // A right click on the first tab, then the first item of the menu the pane opened.
        let opened: std::rc::Rc<std::cell::RefCell<Option<Entity<ContextMenu>>>> =
            Default::default();
        let keep = |cx: &mut VisualTestContext| {
            let opened = opened.clone();
            cx.update(|_, cx| {
                let build = cx.global::<workspace::TabMenu>().0.clone();
                cx.set_global(workspace::TabMenu(std::rc::Rc::new(
                    move |pane, ix, window, cx| {
                        let menu = build(pane, ix, window, cx);
                        *opened.borrow_mut() = Some(menu.clone());
                        menu
                    },
                )));
            });
        };
        let choose_first = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let tab = cx.debug_bounds("TAB-0").expect("the first tab is drawn");
            let at = tab.center();
            cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
            cx.run_until_parked();
            let menu = opened
                .borrow_mut()
                .take()
                .expect("the pane opened Tessera's menu");
            menu.update_in(cx, |menu, window, cx| {
                menu.select_first(&Default::default(), window, cx);
                menu.confirm(&Default::default(), window, cx);
            });
            cx.run_until_parked();
        };
        let names = |cx: &mut VisualTestContext| {
            pane.read_with(cx, |pane, cx| {
                pane.items()
                    .map(|item| {
                        let text = item.tab_content_text(0, cx).to_string();
                        text.rsplit('/').next().unwrap_or_default().to_owned()
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(names(cx), ["a.txt", "b.txt"]);
        // Built in: the first item is Close, and it closes the tab clicked, not the active one.
        cx.update(|_, cx| set_tab_menu(None, cx));
        keep(cx);
        choose_first(cx);
        assert_eq!(names(cx), ["b.txt"]);
        let xml = br#"<NotepadPlus><TabContextMenu>
            <Item MenuEntryName="Edit" MenuItemName="Duplicate Current Line"/>
            </TabContextMenu></NotepadPlus>"#;
        cx.update(|_, cx| set_tab_menu(Some(xml), cx));
        keep(cx);
        choose_first(cx);
        let text = workspace.update(cx, |workspace, cx| {
            let editor = workspace.active_item_as::<Editor>(cx).expect("editor");
            editor.read(cx).text(cx)
        });
        assert_eq!(text, "cd\ncd\n");
    }

    /// VIEW-TABCM-1: an item clicked with the mouse runs on the tab's document: Pin Tab pins
    /// the tab, which then offers Unpin Tab (`NppNotification.cpp:1217-1242`); Save is greyed
    /// on a clean document, so a click on it does nothing (`:1178-1179`).
    #[gpui::test]
    async fn a_clicked_tab_menu_item_runs_on_its_tab(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "ab\n");
        let (window, workspace, _editor) = window_with(path.clone(), cx).await;
        let second = path.with_file_name("b.txt");
        std::fs::write(&second, "cd\n").expect("write");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(second, Default::default(), window, cx)
            })
            .await
            .expect("opens");
        cx.update(|_, cx| set_tab_menu(None, cx));
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        let draw = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let open_menu = |cx: &mut VisualTestContext| {
            draw(cx);
            let at = cx.debug_bounds("TAB-0").expect("the first tab").center();
            cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
            draw(cx);
        };
        let click = |item: &'static str, cx: &mut VisualTestContext| {
            let at = cx
                .debug_bounds(item)
                .unwrap_or_else(|| panic!("{item} is in the menu"))
                .center();
            cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
            cx.simulate_click(at, gpui::Modifiers::none());
            draw(cx);
        };
        let pinned = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.pinned_count());

        open_menu(cx);
        click("MENU_ITEM-Pin Tab", cx);
        assert_eq!(pinned(cx), 1, "Pin Tab pins the tab clicked");
        open_menu(cx);
        assert!(cx.debug_bounds("MENU_ITEM-Pin Tab").is_none());
        click("MENU_ITEM-Unpin Tab", cx);
        assert_eq!(pinned(cx), 0, "Unpin Tab unpins it");

        let names = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.items().count());
        open_menu(cx);
        click("MENU_ITEM-Save", cx);
        assert!(
            cx.debug_bounds("MENU_ITEM-Save").is_some(),
            "a greyed item keeps the menu open"
        );
        click("MENU_ITEM-Close", cx);
        assert_eq!(names(cx), 1, "Close closes the tab clicked");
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
