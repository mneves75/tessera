//! Notepad++'s toolbar (VIEW-TOOLBAR-1, 06-commands): its buttons in `toolBarIcons` order
//! (`npp_core::toolbar::BUTTONS`) along the top of each window, under the menu bar, as the
//! workspace's title bar item. A button performs its menu item's command through the funnel
//! (CMD-FUNNEL-1), greyed when the menu item is and pressed when it is checked; `ToolBar
//! visible` shows it, the mode's `DarkMode` icon set sizes it and `toolbarButtonsConf.xml` hides
//! buttons (CFG-TOOLBAR-1).

use gpui::{App, Context, IntoElement, Render, Svg, WeakEntity, Window, svg};
use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};
use npp_core::toolbar::{BUTTONS, Look};
use ui::{
    ButtonCommon as _, ButtonLike, Clickable as _, Color, ContextMenu, Disableable as _, IconName,
    PopoverMenu, Toggleable as _, Tooltip, prelude::*, rems_from_px,
};
use workspace::Workspace;

use crate::menus::{Coverage, MenuState};

/// The toolbar of one window.
pub(crate) struct NppToolbar {
    workspace: WeakEntity<Workspace>,
}

/// The [`BUTTONS`] entries `toolbarButtonsConf.xml` hides, read once at start-up as Notepad++
/// reads it (`Parameters.cpp:1661-1673`, `Notepad_plus.cpp:208-214`); `None`, every one shows.
struct HiddenButtons(Option<Vec<bool>>);

impl gpui::Global for HiddenButtons {}

/// Reads `toolbarButtonsConf.xml` from the settings folder through the settings door, bound to
/// `MAX_FILE_BYTES`, once. A file that is missing, too large or does not parse hides nothing.
fn read_hidden_buttons(cx: &mut App) {
    if cx.has_global::<HiddenButtons>() {
        return;
    }
    let bytes = cx
        .try_global::<crate::themes::Themes>()
        .and_then(|themes| themes.root.as_ref())
        .and_then(|root| {
            root.read(
                std::path::Path::new(npp_core::toolbar::BUTTONS_CONF),
                npp_core::formats::MAX_FILE_BYTES,
            )
            .ok()
        });
    let hidden = bytes.and_then(|bytes| {
        npp_core::toolbar::hidden_buttons(&bytes, |name| menu_item(name).0.value)
    });
    cx.set_global(HiddenButtons(hidden));
}

/// Puts the toolbar at the top of `workspace`'s window; it draws again when the preferences or
/// the menu bar's state change.
pub(crate) fn register(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    read_hidden_buttons(cx);
    let handle = cx.weak_entity();
    let bar = cx.new(|cx: &mut Context<NppToolbar>| {
        cx.observe_global::<crate::preferences::Preferences>(|_, cx| cx.notify())
            .detach();
        cx.observe_global::<crate::menus::ShownMenus>(|_, cx| cx.notify())
            .detach();
        NppToolbar { workspace: handle }
    });
    workspace.set_titlebar_item(bar.into(), window, cx);
}

/// The toolbar config.xml gives in the mode Tessera paints.
pub(crate) fn look(cx: &App) -> Look {
    let dark = crate::themes::is_dark(cx);
    cx.try_global::<crate::preferences::Preferences>()
        .map_or_else(
            || Look::from_config(&Default::default(), dark),
            |preferences| Look::from_config(&preferences.config, dark),
        )
}

fn icon(name: &str) -> Option<Svg> {
    macro_rules! glyph {
        ($path:literal) => {
            return Some(svg().data(concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"#,
                r#"<path fill="none" stroke="black" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" d=""#,
                $path,
                r#""/></svg>"#,
            ).as_bytes()))
        };
    }
    let zed_icon = match name {
        "IDM_FILE_NEW" => IconName::Plus,
        "IDM_FILE_OPEN" => IconName::FolderOpen,
        "IDM_FILE_SAVE" => glyph!("M4 3h13l3 3v15H4z M8 3v7h8V3 M8 21v-7h8v7"),
        "IDM_FILE_SAVEALL" => glyph!("M3 6h12l3 3v12H3z M7 6v5h7V6 M7 21v-6h7v6 M7 3h12l3 3v12"),
        "IDM_FILE_CLOSE" => IconName::Close,
        "IDM_FILE_CLOSEALL" => glyph!("M3 8h14v13H3z M7 4h14v13 M7 12l6 5m0-5-6 5"),
        "IDM_FILE_PRINT" => glyph!("M6 8V3h12v5 M6 17H3V8h18v9h-3 M6 14h12v7H6z M6 11h1"),
        "IDM_EDIT_CUT" => IconName::Scissors,
        "IDM_EDIT_COPY" => IconName::Copy,
        "IDM_EDIT_PASTE" => glyph!("M8 5H5v16h14V5h-3 M8 3h8v5H8z M8 12h8 M8 16h8"),
        "IDM_EDIT_UNDO" => IconName::Undo,
        "IDM_EDIT_REDO" => IconName::RotateCw,
        "IDM_SEARCH_FIND" => IconName::MagnifyingGlass,
        "IDM_SEARCH_REPLACE" => IconName::Replace,
        "IDM_VIEW_ZOOMIN" => {
            glyph!("M16 10a6 6 0 1 1-12 0 6 6 0 0 1 12 0z M14.5 14.5 21 21 M7 10h6 M10 7v6")
        }
        "IDM_VIEW_ZOOMOUT" => {
            glyph!("M16 10a6 6 0 1 1-12 0 6 6 0 0 1 12 0z M14.5 14.5 21 21 M7 10h6")
        }
        "IDM_VIEW_SYNSCROLLV" => {
            glyph!("M6 4v16 M3 7l3-3 3 3 M3 17l3 3 3-3 M18 4v16 M15 7l3-3 3 3 M15 17l3 3 3-3")
        }
        "IDM_VIEW_SYNSCROLLH" => {
            glyph!("M4 6h16 M7 3 4 6l3 3 M17 3l3 3-3 3 M4 18h16 M7 15l-3 3 3 3 M17 15l3 3-3 3")
        }
        "IDM_VIEW_WRAP" => IconName::TextWrap,
        "IDM_VIEW_ALL_CHARACTERS" => glyph!("M19 4H9a4.5 4.5 0 0 0 0 9h3 M12 4v16 M16 4v16"),
        "IDM_VIEW_INDENT_GUIDE" => glyph!("M4 4h16 M9 9h11 M9 14h11 M4 20h16 M4 9v2m0 3v2"),
        "IDM_LANG_USER_DLG" => glyph!("M8 6l-5 6 5 6 M16 6l5 6-5 6 M14 5l-4 14"),
        "IDM_VIEW_DOC_MAP" => glyph!("M4 4h16v16H4z M14 4v16 M16.5 8h1 M16.5 11h1 M16.5 14h1"),
        "IDM_VIEW_DOCLIST" => IconName::FileMultiple,
        "IDM_VIEW_FUNC_LIST" => IconName::ListTree,
        "IDM_VIEW_FILEBROWSER" => IconName::FileTree,
        "IDM_VIEW_MONITORING" => IconName::Eye,
        "IDM_MACRO_STARTRECORDINGMACRO" => IconName::Circle,
        "IDM_MACRO_STOPRECORDINGMACRO" => IconName::Stop,
        "IDM_MACRO_PLAYBACKRECORDEDMACRO" => IconName::PlayOutlined,
        "IDM_MACRO_SAVECURRENTMACRO" => glyph!("M4 3h13l3 3v15H4z M8 3v6h8V3 M10 12l5 3-5 3z"),
        "IDM_MACRO_RUNMULTIMACRODLG" => IconName::FastForward,
        _ => return None,
    };
    Some(svg().path(zed_icon.path()))
}

/// The menu item that sends `name`: its command and label, the button's tooltip as Notepad++'s
/// (`ToolBar::getNameStrFromCmd`).
fn menu_item(name: &str) -> (CommandId, &'static str) {
    fn find(entries: &'static [MenuEntry], name: &str) -> Option<(CommandId, &'static str)> {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Popup(_, items) => find(items, name),
            MenuEntry::Item(label, id) if id.name == name => Some((*id, *label)),
            _ => None,
        })
    }
    find(MAIN_MENU, name).expect("a menu command")
}

/// Greyed as its menu item is: a command Tessera does not perform, or one the state greys.
fn greyed(id: CommandId, state: Option<&MenuState>) -> bool {
    crate::menus::coverage(id) == Coverage::Missing
        || state.is_some_and(|state| state.greys(id.name))
}

/// Pressed while its menu item is checked (`_toolBar.setCheck` beside each `checkMenuItem`).
fn pressed(id: CommandId, state: Option<&MenuState>) -> bool {
    state.is_some_and(|state| state.checks(id))
}

impl Render for NppToolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        if !look.visible {
            return h_flex().into_any_element();
        }
        let side = look.icon_set.icon_size();
        let size = rems_from_px(side as f32);
        let button_side = size + rems_from_px(8_f32);
        let gap = rems_from_px(2_f32);
        let padding = rems_from_px(4_f32);
        let workspace = self.workspace.clone();
        let height = (button_side + gap * 2.).to_pixels(window.rem_size()) + px(1.);
        gpui::container_query(move |bounds, window, cx| {
            let rem = window.rem_size();
            let hidden = cx
                .try_global::<HiddenButtons>()
                .and_then(|hidden| hidden.0.as_deref())
                .unwrap_or_default();
            let buttons = BUTTONS
                .iter()
                .enumerate()
                .filter(|(index, _)| !hidden.get(*index).copied().unwrap_or(false))
                .map(|(index, button)| (index, *button))
                .collect::<Vec<_>>();
            let separator_width = px(1.) + (padding * 2.).to_pixels(rem);
            let gap_px = gap.to_pixels(rem);
            let button_width = button_side.to_pixels(rem);
            let available = bounds.width - (padding * 2.).to_pixels(rem);
            let inline_count =
                inline_count(&buttons, available, button_width, separator_width, gap_px);
            let (inline, overflow) = buttons.split_at(inline_count);
            render_bar(
                inline,
                overflow,
                workspace,
                ToolbarMetrics {
                    size,
                    button_side,
                    gap,
                    padding,
                },
                cx,
            )
        })
        .h(height)
        .flex_none()
        .into_any_element()
    }
}

/// Reserve one full button for the chevron only when the row overflows.
fn inline_count(
    buttons: &[(usize, Option<&str>)],
    available: gpui::Pixels,
    button: gpui::Pixels,
    separator: gpui::Pixels,
    gap: gpui::Pixels,
) -> usize {
    let width = |name: Option<&str>| if name.is_some() { button } else { separator };
    let total: gpui::Pixels = buttons.iter().map(|(_, name)| width(*name) + gap).sum();
    if total - gap <= available {
        return buttons.len();
    }
    let mut reserved = button;
    let mut count = 0;
    for (_, name) in buttons {
        reserved += width(*name) + gap;
        if reserved > available {
            break;
        }
        count += 1;
    }
    count
}

struct ToolbarMetrics {
    size: gpui::Rems,
    button_side: gpui::Rems,
    gap: gpui::Rems,
    padding: gpui::Rems,
}

fn render_bar(
    inline: &[(usize, Option<&'static str>)],
    overflow: &[(usize, Option<&'static str>)],
    workspace: WeakEntity<Workspace>,
    metrics: ToolbarMetrics,
    cx: &App,
) -> gpui::AnyElement {
    let ToolbarMetrics {
        size,
        button_side,
        gap,
        padding,
    } = metrics;
    let state = crate::menus::shown(cx);
    let colors = cx.theme().colors();
    let mut bar = h_flex()
        .id("npp-toolbar")
        .debug_selector(|| "TOOLBAR".into())
        .w_full()
        .px(padding)
        .py(gap)
        .gap(gap)
        .overflow_hidden()
        .bg(colors.title_bar_background)
        .border_b_1()
        .border_color(colors.border);
    for &(index, entry) in inline {
        let Some(name) = entry else {
            bar = bar.child(
                div()
                    .h(size)
                    .w_px()
                    .mx(padding)
                    .flex_none()
                    .bg(colors.border),
            );
            continue;
        };
        let (id, label) = menu_item(name);
        let workspace = workspace.clone();
        let click = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            workspace
                .update(cx, |workspace, cx| {
                    crate::menus::run(workspace, id, window, cx)
                })
                .ok();
        };
        let label = label.trim_end_matches("...");
        let disabled = greyed(id, state);
        let selected = pressed(id, state);
        let color = if disabled {
            Color::Disabled
        } else if selected {
            Color::Selected
        } else {
            Color::Default
        };
        let glyph = icon(name)
            .expect("a toolbar icon for every command")
            .size(size)
            .flex_none()
            .text_color(color.color(cx));
        let element = ButtonLike::new(("npp-tool", index))
            .aria_label(label)
            .width(button_side)
            .height(button_side.into())
            .disabled(disabled)
            .toggle_state(selected)
            .tooltip(Tooltip::text(label))
            .on_click(click)
            .child(glyph);
        bar = bar.child(
            div()
                .flex_none()
                .debug_selector(move || format!("TOOLBAR-{}", id.name))
                .child(element),
        );
    }
    if overflow.iter().any(|(_, name)| name.is_some()) {
        let commands = overflow
            .iter()
            .map(|(_, name)| name.map(menu_item))
            .collect::<Vec<_>>();
        let label = "More toolbar commands";
        bar = bar.child(
            div()
                .flex_none()
                .debug_selector(|| "TOOLBAR-MORE".into())
                .child(
                    PopoverMenu::new("npp-toolbar-more")
                        .anchor(gpui::Anchor::TopRight)
                        .attach(gpui::Anchor::BottomRight)
                        .trigger(
                            ButtonLike::new("npp-toolbar-more-button")
                                .aria_label(label)
                                .width(button_side)
                                .height(button_side.into())
                                .tooltip(Tooltip::text(label))
                                .child(
                                    svg()
                                        .path(IconName::ChevronDown.path())
                                        .size(size)
                                        .text_color(Color::Default.color(cx)),
                                ),
                        )
                        .menu(move |window, cx| {
                            let origin = workspace
                                .upgrade()
                                .and_then(|workspace| {
                                    workspace.read(cx).active_pane().read(cx).active_item()
                                })
                                .map(|item| item.item_focus_handle(cx))
                                .or_else(|| window.focused(cx));
                            Some(ContextMenu::build(window, cx, |mut menu, _, cx| {
                                if let Some(focus) = origin {
                                    menu = menu.context(focus);
                                }
                                let state = crate::menus::shown(cx);
                                for command in commands.iter().skip_while(|item| item.is_none()) {
                                    if let Some((id, label)) = *command {
                                        menu = menu.action_checked_with_disabled(
                                            label,
                                            Box::new(crate::menus::NppCommand { id }),
                                            pressed(id, state),
                                            greyed(id, state),
                                        );
                                    } else {
                                        menu = menu.separator();
                                    }
                                }
                                menu
                            }))
                        }),
                ),
        );
    }
    bar.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    /// VIEW-TOOLBAR-1: the toolbar sits at the top of the window, above the tabs, with
    /// Notepad++'s buttons; New performs File > New; Stop Recording is greyed while nothing
    /// records, as its menu item; `visible="no"` hides it; the large sets draw bigger buttons.
    #[gpui::test]
    async fn the_toolbar_follows_config_xml(cx: &mut TestAppContext) {
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "a\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let bounds = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds(selector)
        };
        let wide = gpui::size(px(1400.), px(650.));
        cx.simulate_resize(wide);
        let bar = bounds("TOOLBAR", cx).expect("the toolbar");
        let tab = bounds("TAB-0", cx).expect("the tab");
        assert!(bar.bottom() <= tab.top(), "{bar:?} above {tab:?}");
        assert_eq!(bar.top(), gpui::px(0.), "at the top of the window");
        for name in BUTTONS.iter().flatten() {
            let selector: &'static str = Box::leak(format!("TOOLBAR-{name}").into());
            assert!(bounds(selector, cx).is_some(), "{name}");
        }

        let tabs = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace.active_pane().read(cx).items_len()
            })
        };
        let before = tabs(cx);
        let new = bounds("TOOLBAR-IDM_FILE_NEW", cx).expect("New");
        cx.simulate_click(new.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(tabs(cx), before + 1, "New opened a document");

        cx.simulate_resize(gpui::size(px(420.), px(610.)));
        assert!(bounds("TOOLBAR-IDM_VIEW_WRAP", cx).is_none());
        let more = bounds("TOOLBAR-MORE", cx).expect("the toolbar overflow");
        let wrap = menu_item("IDM_VIEW_WRAP").0;
        let active_wrap =
            |cx: &gpui::VisualTestContext| cx.read(|cx| pressed(wrap, crate::menus::shown(cx)));
        let before = active_wrap(cx);
        cx.simulate_click(more.center(), gpui::Modifiers::none());
        let wrap_menu = bounds("MENU_ITEM-Word wrap", cx).expect("the overflow command");
        cx.simulate_click(wrap_menu.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_ne!(active_wrap(cx), before, "overflow runs the toolbar command");
        cx.simulate_resize(wide);
        assert!(bounds("TOOLBAR-MORE", cx).is_none());
        assert!(bounds("TOOLBAR-IDM_VIEW_WRAP", cx).is_some());

        let idle = MenuState::default();
        let stop = menu_item("IDM_MACRO_STOPRECORDINGMACRO").0;
        assert!(
            greyed(stop, Some(&idle)),
            "Stop Recording greyed while nothing records"
        );
        let recording = MenuState {
            recording: true,
            ..MenuState::default()
        };
        assert!(!greyed(stop, Some(&recording)));

        let small = bounds("TOOLBAR-IDM_FILE_NEW", cx).expect("New").size;
        prefer("DarkMode", "lightToolBarIconSet", "1", cx);
        prefer("DarkMode", "darkToolBarIconSet", "1", cx);
        let large = bounds("TOOLBAR-IDM_FILE_NEW", cx).expect("New").size;
        assert!(large.height > small.height, "{large:?} over {small:?}");

        prefer("ToolBar", "visible", "no", cx);
        assert!(bounds("TOOLBAR-IDM_FILE_NEW", cx).is_none(), "hidden");
        let bar = bounds("TOOLBAR", cx);
        assert!(
            bar.is_none_or(|bar| bar.size.height == gpui::px(0.)),
            "{bar:?}"
        );
    }

    /// CMD-STATE-1 and CMD-CHECK-1 on the toolbar: Save and Undo are greyed on a clean file as
    /// their menu items are (`enableCommand(…, MENU | TOOLBAR)`, `Notepad_plus.cpp:2769`,
    /// `:2834`), and Word wrap, Show Indent Guide and Function List show pressed while their
    /// items are checked, and stop when unchecked (`_toolBar.setCheck`, `NppCommands.cpp:2713`, `:2734`, `:1281`).
    #[gpui::test]
    async fn the_toolbar_follows_the_menu_state(cx: &mut TestAppContext) {
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "a\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let state = || cx.read(|cx| crate::menus::shown(cx).cloned());
        let shown = state();
        for name in [
            "IDM_FILE_SAVE",
            "IDM_FILE_SAVEALL",
            "IDM_EDIT_UNDO",
            "IDM_EDIT_PASTE",
        ] {
            assert!(greyed(menu_item(name).0, shown.as_ref()), "{name}");
        }
        let toggles = [
            "IDM_VIEW_WRAP",
            "IDM_VIEW_INDENT_GUIDE",
            "IDM_VIEW_FUNC_LIST",
        ];
        let before: Vec<bool> = toggles
            .iter()
            .map(|name| pressed(menu_item(name).0, shown.as_ref()))
            .collect();
        for name in toggles {
            let id = menu_item(name).0;
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        crate::menus::run(workspace, id, window, cx)
                    })
                })
                .expect("window");
            cx.run_until_parked();
        }
        let shown = cx.read(|cx| crate::menus::shown(cx).cloned());
        for (name, was) in toggles.iter().zip(before) {
            assert_eq!(
                pressed(menu_item(name).0, shown.as_ref()),
                !was,
                "{name} flips"
            );
        }
    }

    /// CFG-TOOLBAR-1: `toolbarButtonsConf.xml` in the settings folder, read through the settings
    /// door, hides the buttons it names (`ToolBar::initHideButtonsConf`, `ToolBar.cpp:106-149`);
    /// one that does not parse hides nothing (`Parameters.cpp:1667-1672`).
    #[gpui::test]
    async fn toolbar_buttons_conf_hides_buttons(cx: &mut TestAppContext) {
        let (window, _workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "a\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let folder = tempfile::tempdir().expect("a folder");
        let real = folder.path().canonicalize().expect("real");
        let shows = |bytes: &[u8], name: &'static str, cx: &mut gpui::VisualTestContext| {
            let file = real.join(npp_core::toolbar::BUTTONS_CONF);
            std::fs::write(file, bytes).expect("written");
            cx.update(|window, cx| {
                cx.update_global::<crate::themes::Themes, _>(|themes, _| {
                    themes.root = Some(safe_save::settings::Root::open(&real).expect("door"));
                });
                cx.remove_global::<HiddenButtons>();
                read_hidden_buttons(cx);
                window.refresh();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let selector: &'static str = Box::leak(format!("TOOLBAR-{name}").into());
            cx.debug_bounds(selector).is_some()
        };
        let conf = br#"<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus><ToolbarButtons><Standard hideAll="no">
<Button hide="yes" index="0" id="41001" name="New" />
<Button hide="yes" index="2" id="41007" name="a wrong id" />
</Standard></ToolbarButtons></NotepadPlus>"#;
        assert!(!shows(conf, "IDM_FILE_NEW", cx), "New hidden");
        assert!(shows(conf, "IDM_FILE_OPEN", cx));
        assert!(
            shows(conf, "IDM_FILE_SAVE", cx),
            "an id that is not the button's"
        );
        assert!(
            shows(b"<NotepadPlus><ToolbarButtons>", "IDM_FILE_NEW", cx),
            "malformed"
        );
        let all = br#"<NotepadPlus><ToolbarButtons><Standard hideAll="yes"/></ToolbarButtons></NotepadPlus>"#;
        assert!(!shows(all, "IDM_FILE_OPEN", cx), "hideAll");
    }

    fn prefer(entry: &str, attr: &str, raw: &str, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change(entry, Some(attr), raw));
            })
        });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}
