//! View > Tab > Apply Color 1-5 and Remove Color (06-commands, VIEW-TABCOL-1;
//! `NppCommands.cpp:1307-1325`): each tab may hold one of five colours, drawn as Notepad++'s tab
//! bar draws them (`TabBar.cpp:1535-1600`) through the vendored `workspace` and `ui` tint hook,
//! and kept in session.xml's `tabColourId`.

use std::collections::HashMap;

use gpui::{App, Context, Entity, EntityId, Global, Hsla, Window};
use npp_core::tab_bar::Look;
use npp_core::theme::{TAB_COLOURS, tab_colour, tab_hues};
use theme::ActiveTheme as _;
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them). They change view state, so plugins may not run
/// them (`plugins::PLUGIN_COMMANDS`).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_VIEW_TAB_COLOUR_NONE",
    "IDM_VIEW_TAB_COLOUR_1",
    "IDM_VIEW_TAB_COLOUR_2",
    "IDM_VIEW_TAB_COLOUR_3",
    "IDM_VIEW_TAB_COLOUR_4",
    "IDM_VIEW_TAB_COLOUR_5",
];

pub(crate) const REACHES_OUT: &[&str] = &[];

/// Each tab's colour, 0 to 4, by its item: Notepad++ keeps it per tab of each view
/// (`DocTabView::setIndividualTabColour`), so a document's clone in the other view has its own.
#[derive(Default)]
struct TabColours(HashMap<EntityId, usize>);

impl Global for TabColours {}

/// Installs the tint every pane asks for when it draws a tab, and the tab bar's behavior from
/// config.xml's `TabBar` (VIEW-TABBAR-1), again whenever the preferences change.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(TabColours::default());
    cx.set_global(workspace::TabTint(Box::new(|item, active, focused, cx| {
        tint(item.item_id(), active, focused, cx)
    })));
    crate::title::init(cx);
    cx.set_global(editor::MinimapPreview(minimap_preview));
    apply_look(cx);
    cx.observe_global::<crate::preferences::Preferences>(apply_look)
        .detach();
}

/// config.xml's `TabBar` and `darkTabUseTheme`, Notepad++'s defaults without preferences.
pub(crate) fn look(cx: &App) -> Look {
    cx.try_global::<crate::preferences::Preferences>()
        .map_or_else(
            || Look::from_config(&Default::default()),
            |preferences| Look::from_config(&preferences.config),
        )
}

fn misc_bool(cx: &App, attr: &str) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .is_some_and(|preferences| preferences.config.value("MISC", Some(attr)) == Some("yes"))
}

/// Gives the panes the tab bar's behavior; `reduce` off draws the taller tabs.
fn apply_look(cx: &mut App) {
    let look = look(cx);
    let peek_on_tab = misc_bool(cx, "docPeekOnTab");
    let peek_on_map = misc_bool(cx, "docPeekOnMap");
    if cx.try_global::<Applied>().is_some_and(|applied| {
        applied.0 == look && applied.1 == peek_on_tab && applied.2 == peek_on_map
    }) {
        return;
    }
    let len = look.compact_label_len;
    cx.set_global(workspace::TabBarLook {
        append_new_tabs: true,
        drag_and_drop: look.drag_and_drop,
        pin_button: look.pin_button,
        show_only_pinned_button: look.show_only_pinned_button,
        double_click_to_close: look.double_click_to_close,
        close: Some(std::rc::Rc::new(super::close::close_tab)),
        border_width: gpui::px(f32::from(look.border_width)),
        layout: if look.vertical {
            workspace::TabLayout::Column
        } else if look.multi_line {
            workspace::TabLayout::Rows
        } else {
            workspace::TabLayout::Row
        },
        label: (len > 0).then(|| {
            std::rc::Rc::new(move |title: &str| {
                npp_core::tab_bar::compact_label(title, len).map(Into::into)
            }) as std::rc::Rc<dyn Fn(&str) -> Option<gpui::SharedString>>
        }),
    });
    if look.reduce {
        if cx.has_global::<ui::LargeTabs>() {
            cx.remove_global::<ui::LargeTabs>();
        }
    } else {
        cx.set_global(ui::LargeTabs);
    }
    if peek_on_tab {
        cx.set_global(workspace::TabPeek(std::rc::Rc::new(peek)));
    } else if cx.has_global::<workspace::TabPeek>() {
        cx.remove_global::<workspace::TabPeek>();
    }
    if peek_on_map {
        cx.set_global(workspace::TabHoverTracking);
    } else if cx.has_global::<workspace::TabHoverTracking>() {
        cx.remove_global::<workspace::TabHoverTracking>();
    }
    cx.set_global(Applied(look, peek_on_tab, peek_on_map));
    cx.refresh_windows();
}

/// How many lines and characters of a line the peek shows.
const PEEK_LINES: u32 = 20;
const PEEK_COLUMNS: usize = 100;

/// `MISC docPeekOnTab` (`NppNotification.cpp:684-716`, `DocumentPeeker::doDialog`,
/// `documentSnapshot.cpp:46-95`): a hovered tab whose document no view shows peeks at it, from
/// the line its view last showed at the top, in the buffer's font, with no caret or margin.
fn peek(
    item: &dyn workspace::ItemHandle,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpui::AnyView> {
    let on = cx
        .try_global::<crate::preferences::Preferences>()
        .is_some_and(|preferences| {
            preferences.config.value("MISC", Some("docPeekOnTab")) == Some("yes")
        });
    if !on {
        return None;
    }
    let editor = item.act_as::<editor::Editor>(cx)?;
    let workspace = window_workspace(window, cx);
    let buffer = peekable_buffer(&editor, workspace.as_ref().map(|ws| ws.read(cx)), cx)?;
    let top = editor.update(cx, |editor, cx| editor.scroll_position(cx).y.max(0.)) as u32;
    let lines = peek_lines(&buffer.read(cx).snapshot(), top);
    Some(gpui::AppContext::new(cx, |_| Peek(lines)).into())
}

/// Notepad++ uses the hovered tab's document only while it is absent from both views
/// (`NppNotification.cpp:718–743`).
fn minimap_preview(window: &Window, cx: &App) -> Option<Entity<editor::Editor>> {
    let preferences = cx.try_global::<crate::preferences::Preferences>()?;
    if preferences.config.value("MISC", Some("docPeekOnMap")) != Some("yes") {
        return None;
    }

    let workspace = window_workspace(window, cx)?;
    let workspace = workspace.read(cx);
    let mut hovered = workspace
        .panes()
        .iter()
        .filter_map(|pane| pane.read(cx).hovered_tab());
    let editor = hovered.next()?.act_as::<editor::Editor>(cx)?;
    if hovered.next().is_some() {
        return None;
    }
    peekable_buffer(&editor, Some(workspace), cx)?;
    Some(editor)
}

fn window_workspace(window: &Window, cx: &App) -> Option<Entity<Workspace>> {
    Some(
        window
            .root::<workspace::MultiWorkspace>()
            .flatten()?
            .read(cx)
            .workspace()
            .clone(),
    )
}

fn peekable_buffer(
    editor: &Entity<editor::Editor>,
    workspace: Option<&Workspace>,
    cx: &App,
) -> Option<Entity<language::Buffer>> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    // `pBuf != currentBufMain && pBuf != currentBufSub`: a document a view shows is not peeked.
    let shown = workspace.is_some_and(|workspace| {
        workspace.panes().iter().any(|pane| {
            pane.read(cx)
                .active_item()
                .and_then(|item| item.act_as::<editor::Editor>(cx))
                .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                .is_some_and(|other| other == buffer)
        })
    });
    (!shown).then_some(buffer)
}

/// The peek's text: [`PEEK_LINES`] lines from row `top`, each cut to [`PEEK_COLUMNS`] characters.
fn peek_lines(snapshot: &text::BufferSnapshot, top: u32) -> Vec<gpui::SharedString> {
    let last = snapshot.max_point().row;
    (top.min(last)..=(top + PEEK_LINES - 1).min(last))
        .map(|row| {
            let start = snapshot.point_to_offset(text::Point::new(row, 0));
            let end = snapshot.point_to_offset(text::Point::new(row, snapshot.line_len(row)));
            // Chunk by chunk, stopping at the last character shown: a line is never collected.
            snapshot
                .text_for_range(start..end)
                .flat_map(str::chars)
                .take(PEEK_COLUMNS)
                .collect::<String>()
                .into()
        })
        .collect()
}

/// The peek's lines.
struct Peek(Vec<gpui::SharedString>);

impl gpui::Render for Peek {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
        use settings::Settings as _;
        let settings = theme_settings::ThemeSettings::get_global(cx);
        let colours = cx.theme().colors();
        gpui::div()
            .debug_selector(|| "TAB-PEEK".to_owned())
            .p_1()
            .bg(colours.editor_background)
            .text_color(colours.editor_foreground)
            .border_1()
            .border_color(colours.border)
            .font(settings.buffer_font.clone())
            .text_size(settings.buffer_font_size(cx) * 0.8)
            .children(self.0.iter().map(|line| {
                gpui::div().whitespace_nowrap().child(if line.is_empty() {
                    gpui::SharedString::from(" ")
                } else {
                    line.clone()
                })
            }))
    }
}

/// The look last given to the panes.
struct Applied(Look, bool, bool);

impl Global for Applied {}

/// The colour the tab of `item` holds.
pub(crate) fn colour(item: EntityId, cx: &App) -> Option<usize> {
    cx.try_global::<TabColours>()?.0.get(&item).copied()
}

/// Gives the tab of `item` colour `colour` (0 to 4), or none.
pub(crate) fn set_colour(item: EntityId, colour: Option<usize>, cx: &mut App) {
    let colours = &mut cx.default_global::<TabColours>().0;
    match colour.filter(|colour| *colour < TAB_COLOURS) {
        Some(colour) => colours.insert(item, colour),
        None => colours.remove(&item),
    };
    cx.refresh_windows();
}

fn rgb([r, g, b]: [u8; 3]) -> Hsla {
    gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
}

/// The hue of the colour the tab of `item` holds, saturated when `focused`.
pub(crate) fn individual(item: EntityId, focused: bool, cx: &App) -> Option<Hsla> {
    let index = colour(item, cx)?;
    let dark = matches!(cx.theme().appearance, theme::Appearance::Dark);
    let files = cx
        .try_global::<crate::themes::Themes>()
        .map(|themes| &themes.files);
    let stylers = files
        .and_then(|files| if dark { &files.dark } else { &files.light }.as_ref())
        .map(|file| &file.stylers);
    Some(rgb(tab_colour(
        tab_hues(stylers, dark)[index],
        dark,
        focused,
    )))
}

/// `TabBar::drawItem` (`TabBar.cpp:1448-1600`) as a background and a top bar.
///
/// The active tab keeps its background; with `drawTopBar` its top bar is the tab's colour, the
/// saturated hue while its view has the focus (`getIndividualTabColor`, `Parameters.cpp:9440-9466`),
/// or *Active tab focused indicator* / *unfocused indicator* (`Notepad_plus.cpp:6705-6716`).
/// An inactive tab with a colour is filled with its hue; without one, with `drawInactiveTab`,
/// with *Inactive tabs*' background, except in dark mode with `darkTabUseTheme` off, where dark
/// mode's colour is the theme's own (`TabBar.cpp:1459-1464`); without `drawInactiveTab`, with
/// the active tab's. Hues come from the appearance's styles (`initTabCustomColors`,
/// `Parameters.cpp:9361-9426`).
pub(crate) fn tint(
    item: EntityId,
    active: bool,
    focused: bool,
    cx: &App,
) -> (Option<Hsla>, Option<Hsla>) {
    // Asked for each tab on every draw: the look is the one applied, not read again from config.
    let read;
    let look = match cx.try_global::<Applied>() {
        Some(Applied(look, ..)) => look,
        None => {
            read = look(cx);
            &read
        }
    };
    let dark = matches!(cx.theme().appearance, theme::Appearance::Dark);
    let individual = individual(item, active && focused, cx);
    let widget = |name: &str, background: bool, default: [u8; 3]| {
        let style = crate::highlight::widget(name, cx);
        let colour = style.and_then(|style| if background { style.bg } else { style.fg }.rgb());
        rgb(colour.unwrap_or(default))
    };
    if active {
        let bar = look.draw_top_bar.then(|| {
            individual.unwrap_or_else(|| {
                if focused {
                    widget("Active tab focused indicator", false, [0xFA, 0xAA, 0x3C])
                } else {
                    widget("Active tab unfocused indicator", false, [0xFA, 0xD2, 0x96])
                }
            })
        });
        return (None, bar);
    }
    let fill = if individual.is_some() {
        individual
    } else if !look.draw_inactive_tab {
        Some(cx.theme().colors().tab_active_background)
    } else if dark && !look.dark_tab_use_theme {
        None
    } else {
        Some(widget("Inactive tabs", true, [0xC0, 0xC0, 0xC0]))
    };
    (fill, None)
}

/// `NppCommands.cpp:1307-1325`: the active tab of the active view takes the colour, or loses it.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let colour = name
        .strip_prefix("IDM_VIEW_TAB_COLOUR_")
        .and_then(|n| n.parse::<usize>().ok())
        .map(|n| n - 1);
    if let Some(item) = workspace.active_item(cx) {
        set_colour(item.item_id(), colour, cx);
    }
    super::done()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::{BorrowAppContext as _, TestAppContext};

    use super::super::file::tests::{run, window_with_files};
    use super::*;

    type Seen = Arc<Mutex<Vec<(EntityId, bool, (Option<Hsla>, Option<Hsla>))>>>;

    /// VIEW-TABCOL-1: Apply Color 2 gives the active tab colour 2; the pane asks the tint hook as
    /// it draws each tab, an inactive coloured tab is filled with "Tab color 2" and the active one
    /// gets the saturated hue as its top bar; Remove Color takes it off. The commands are view
    /// state: performed by `tessera-cli run`, never by a plugin.
    #[gpui::test]
    async fn tab_colours_tint_inactive_tabs_and_bar_the_active_one(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a\n"), ("b.txt", "b\n")]).await;
        let seen: Seen = Arc::default();
        let record = seen.clone();
        cx.update(|cx| {
            cx.set_global(workspace::TabTint(Box::new(
                move |item, active, focused, cx| {
                    let tinted = tint(item.item_id(), active, focused, cx);
                    record
                        .lock()
                        .expect("lock")
                        .push((item.item_id(), active, tinted));
                    tinted
                },
            )))
        });
        let items: Vec<EntityId> = workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_pane()
                .read(cx)
                .items()
                .map(|item| item.item_id())
                .collect()
        });
        let (a, b) = (items[0], items[1]);
        run(cx, window, &workspace, "IDM_VIEW_TAB_COLOUR_2");
        assert_eq!(cx.update(|cx| colour(b, cx)), Some(1));
        assert_eq!(cx.update(|cx| colour(a, cx)), None);

        let drawn = |active: usize, cx: &mut TestAppContext| {
            seen.lock().expect("lock").clear();
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.active_pane().update(cx, |pane, cx| {
                            pane.activate_item(active, true, true, window, cx)
                        })
                    });
                    window.refresh();
                })
                .expect("window");
            cx.run_until_parked();
            gpui::VisualTestContext::from_window(window.into(), cx)
                .update(|window, cx| window.draw(cx).clear(cx));
            seen.lock().expect("lock").clone()
        };
        let expected = |active: bool, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let dark = matches!(cx.theme().appearance, theme::Appearance::Dark);
                let files = &cx.global::<crate::themes::Themes>().files;
                let stylers = if dark { &files.dark } else { &files.light }.clone();
                let [r, g, b] = tab_colour(
                    tab_hues(stylers.as_ref().map(|file| &file.stylers), dark)[1],
                    dark,
                    active,
                );
                (
                    dark,
                    Hsla::from(gpui::rgb(u32::from_be_bytes([0, r, g, b]))),
                )
            })
        };

        let tabs = drawn(0, cx);
        let (dark, fill) = expected(false, cx);
        assert!(tabs.contains(&(b, false, (Some(fill), None))), "{tabs:?}");
        // Uncoloured, the active tab has Notepad++'s indicator as its top bar (drawTopBar).
        assert!(
            tabs.iter().any(|(item, active, (fill, bar))| *item == a
                && *active
                && fill.is_none()
                && bar.is_some()),
            "{tabs:?}"
        );
        if !dark {
            assert_eq!(
                Hsla::from(gpui::rgb(0xDBF3CB)).to_rgb(),
                fill.to_rgb(),
                "stylers.model.xml:2020"
            );
        }

        let tabs = drawn(1, cx);
        let (_, saturated) = expected(true, cx);
        let (_, pale) = expected(false, cx);
        assert!(
            tabs.contains(&(b, true, (None, Some(saturated))))
                || tabs.contains(&(b, true, (None, Some(pale)))),
            "{tabs:?}"
        );
        let inactive = cx.update(|cx| tint(a, false, false, cx));
        assert!(tabs.contains(&(a, false, inactive)), "{tabs:?}");

        run(cx, window, &workspace, "IDM_VIEW_TAB_COLOUR_NONE");
        assert_eq!(cx.update(|cx| colour(b, cx)), None);
        let tabs = drawn(1, cx);
        assert!(
            !tabs
                .iter()
                .any(|(item, _, (_, bar))| *item == b
                    && (*bar == Some(saturated) || *bar == Some(pale))),
            "{tabs:?}"
        );

        for name in STAYS_IN {
            assert!(!crate::plugins::PLUGIN_COMMANDS.contains(name), "{name}");
        }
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

    /// `docPeekOnTab` (`NppNotification.cpp:684-716`): the hook the vendored pane asks for a
    /// hovered tab's tooltip peeks at a document no view shows; off, or for the active tab, it
    /// gives none and the tooltip is the path as before. The hook is called directly: a test that
    /// waits for GPUI's tooltip delay leaves state behind that later wrap tests read
    /// (`commands::view::tests::padding_narrows_the_text`).
    #[gpui::test]
    async fn a_hovered_tab_peeks_at_its_document(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "alpha\n"), ("b.txt", "beta\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let peeked = |ix: usize, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                let item = workspace
                    .read(cx)
                    .active_pane()
                    .read(cx)
                    .items()
                    .nth(ix)
                    .expect("a tab")
                    .boxed_clone();
                let Some(hook) = cx
                    .try_global::<workspace::TabPeek>()
                    .map(|peek| peek.0.clone())
                else {
                    return false;
                };
                hook(&*item, window, cx).is_some()
            })
        };
        assert!(!peeked(0, cx), "off");
        prefer("MISC", "docPeekOnTab", "yes", cx);
        assert!(peeked(0, cx), "the inactive tab peeks");
        assert!(!peeked(1, cx), "the active one does not");
        prefer("MISC", "docPeekOnTab", "no", cx);
        assert!(!peeked(0, cx), "off again");
    }

    /// A live tab hover previews its dirty document in the map without activating it.
    #[gpui::test]
    async fn document_map_peeks_without_activating_the_tab(cx: &mut TestAppContext) {
        use editor::Editor;
        use gpui::{Modifiers, point, px};

        let (window, workspace) = window_with_files(
            cx,
            &[("a.rs", "fn first() {}\n"), ("b.rs", "fn second() {}\n")],
        )
        .await;
        let (peeked, active) = workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.active_pane().read(cx);
            let peeked = pane
                .items()
                .next()
                .and_then(|item| item.act_as::<Editor>(cx))
                .expect("inactive editor");
            let active = workspace
                .active_item_as::<Editor>(cx)
                .expect("active editor");
            (peeked, active)
        });
        let dirty_text = "fn edited() {\n    println!(\"preview\");\n}\n";
        window
            .update(cx, |_, window, cx| {
                peeked.update(cx, |editor, cx| editor.set_text(dirty_text, window, cx));
            })
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let hover_tab = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            draw(cx);
            let center = cx.debug_bounds(selector).expect("tab bounds").center();
            cx.simulate_mouse_move(center, None, Modifiers::none());
            draw(cx);
        };
        let preview_is_drawn =
            |cx: &mut gpui::VisualTestContext| cx.debug_bounds("DOCUMENT-MAP-PEEK").is_some();
        let move_off_tabs = |cx: &mut gpui::VisualTestContext| {
            cx.simulate_mouse_move(point(px(350.), px(200.)), None, Modifiers::none());
            draw(cx);
        };

        prefer("MISC", "docPeekOnMap", "yes", cx);
        hover_tab("TAB-0", cx);
        assert!(!preview_is_drawn(cx), "hidden map stays hidden");

        cx.update(|_, cx| crate::panels::document_map::toggle(cx));
        hover_tab("TAB-1", cx);
        assert!(!preview_is_drawn(cx), "the active tab preserves the map");
        hover_tab("TAB-0", cx);
        assert!(
            preview_is_drawn(cx),
            "the visible map previews the hovered tab"
        );
        peeked.read_with(cx, |editor, cx| {
            let minimap = editor.minimap().expect("hovered minimap").read(cx);
            assert!(
                minimap.visible_line_count().is_some(),
                "minimap was laid out"
            );
            assert_eq!(minimap.text(cx), dirty_text);
        });
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx)),
            Some(active)
        );

        move_off_tabs(cx);
        assert!(
            !preview_is_drawn(cx),
            "leaving the tabs restores the active map"
        );
        hover_tab("TAB-0", cx);
        assert!(preview_is_drawn(cx), "hover starts the preview again");
        prefer("MISC", "docPeekOnMap", "no", cx);
        draw(cx);
        assert!(
            !preview_is_drawn(cx),
            "turning the preference off restores the map"
        );
        move_off_tabs(cx);
    }

    /// `docPeekOnTab` on a huge one-line document: the peek reads at most [`PEEK_COLUMNS`]
    /// characters of each line, never the whole line (`documentSnapshot.cpp:46-95` shows a
    /// window's worth). 64 MB on one line takes well under the bound.
    #[test]
    fn the_peek_reads_only_the_start_of_a_huge_line() {
        let mut text = "é".repeat(PEEK_COLUMNS + 1);
        text.push_str(&"x".repeat(64 << 20));
        text.push_str("\nsecond\n");
        let buffer = text::Buffer::new(
            text::ReplicaId::LOCAL,
            text::BufferId::new(1).expect("an id"),
            text,
        );
        let snapshot = buffer.snapshot();
        let started = std::time::Instant::now();
        let lines = peek_lines(snapshot, 0);
        let took = started.elapsed();
        assert_eq!(lines[0].as_ref(), "é".repeat(PEEK_COLUMNS));
        assert_eq!(lines[1].as_ref(), "second");
        assert_eq!(lines.len(), 3);
        assert!(
            took < std::time::Duration::from_millis(20),
            "the peek took {took:?} on a 64 MB line"
        );
    }

    /// VIEW-TABBAR-1, the tints: `drawTopBar` gives the active tab Notepad++'s indicator, the
    /// focused one or the unfocused one; `drawInactiveTab` fills an inactive tab with
    /// *Inactive tabs*' background (in light mode, or dark with `darkTabUseTheme`), and off with
    /// the active tab's.
    #[gpui::test]
    async fn tab_tints_follow_draw_top_bar_and_draw_inactive_tab(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a\n"), ("b.txt", "b\n")]).await;
        let item = workspace.read_with(cx, |workspace, cx| {
            workspace.active_item(cx).expect("an item").item_id()
        });
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let tinted = |active, focused, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| tint(item, active, focused, cx))
        };
        let widget = |name: &str, background: bool, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let style = crate::highlight::widget(name, cx).expect("the style");
                rgb(if background { style.bg } else { style.fg }
                    .rgb()
                    .expect("a colour"))
            })
        };
        let focused = widget("Active tab focused indicator", false, cx);
        let unfocused = widget("Active tab unfocused indicator", false, cx);
        assert_eq!(tinted(true, true, cx), (None, Some(focused)));
        assert_eq!(tinted(true, false, cx), (None, Some(unfocused)));
        let dark = cx.update(|_, cx| matches!(cx.theme().appearance, theme::Appearance::Dark));
        let inactive = widget("Inactive tabs", true, cx);
        if dark {
            assert_eq!(tinted(false, true, cx), (None, None), "dark mode's own");
            prefer("DarkMode", "darkTabUseTheme", "yes", cx);
        }
        assert_eq!(tinted(false, true, cx), (Some(inactive), None));
        prefer("TabBar", "drawTopBar", "no", cx);
        assert_eq!(tinted(true, true, cx), (None, None));
        prefer("TabBar", "drawInactiveTab", "no", cx);
        let active = cx.update(|_, cx| cx.theme().colors().tab_active_background);
        assert_eq!(tinted(false, true, cx), (Some(active), None));
    }

    /// VIEW-TABBAR-1 through the vendored pane: every tab has a pin button that pins it
    /// (`pinButton`), an unpinned one none with `showOnlyPinnedButton`; `reduce` off draws taller
    /// tabs; `dragAndDrop` off keeps a dragged tab in place; `doubleClick2Close` closes the tab
    /// double clicked; `tabCompactLabelLen` compacts the label (`Buffer.cpp:294-305`).
    #[gpui::test]
    async fn the_tab_bar_follows_config_xml(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]).await;
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let names = |cx: &mut gpui::VisualTestContext| {
            pane.read_with(cx, |pane, cx| {
                pane.items()
                    .map(|item| item.tab_content_text(0, cx).to_string())
                    .collect::<Vec<_>>()
            })
        };
        let bounds = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds(selector)
        };
        assert!(
            bounds("TAB-PIN-1", cx).is_some(),
            "an unpinned tab's pin button"
        );
        let pin = bounds("TAB-PIN-0", cx).expect("the pin button");
        cx.simulate_click(pin.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(
            pane.read_with(cx, |pane, _| pane.pinned_count() == 1),
            "pinned"
        );
        prefer("TabBar", "showOnlyPinnedButton", "yes", cx);
        assert!(
            bounds("TAB-PIN-1", cx).is_none(),
            "only pinned tabs have one"
        );
        assert!(bounds("TAB-PIN-0", cx).is_some());
        prefer("TabBar", "pinButton", "no", cx);
        assert!(bounds("TAB-PIN-0", cx).is_none(), "no pin buttons");

        let short = bounds("TAB-1", cx).expect("a tab").size.height;
        prefer("TabBar", "reduce", "no", cx);
        let tall = bounds("TAB-1", cx).expect("a tab").size.height;
        assert!(tall > short, "{tall:?} > {short:?}");

        let drag = |cx: &mut gpui::VisualTestContext| {
            let from = bounds("TAB-1", cx).expect("a tab").center();
            let to = bounds("TAB-2", cx).expect("a tab").center();
            cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
            for step in 1..=10 {
                let at = from + (to - from) * (step as f32 / 10.);
                cx.simulate_mouse_move(at, gpui::MouseButton::Left, gpui::Modifiers::none());
            }
            cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        let before = names(cx);
        prefer("TabBar", "dragAndDrop", "no", cx);
        drag(cx);
        assert_eq!(names(cx), before, "no drag");
        prefer("TabBar", "dragAndDrop", "yes", cx);
        drag(cx);
        assert_ne!(names(cx), before, "dragged");

        prefer("TabBar", "doubleClick2Close", "yes", cx);
        let count = names(cx).len();
        double_click(bounds("TAB-2", cx).expect("a tab").center(), cx);
        assert_eq!(names(cx).len(), count - 1, "the double click closed it");

        prefer("TabBar", "tabCompactLabelLen", "4", cx);
        let label = cx.update(|_, cx| {
            cx.global::<workspace::TabBarLook>()
                .label
                .as_ref()
                .and_then(|label| label("abcdef.txt"))
        });
        assert_eq!(label.as_deref(), Some("a..."));
    }

    /// `ScintillaPrimaryView borderWidth` (`DocTabView::reSizeTo`, `DocTabView.cpp:263-284`):
    /// the editor stands that many pixels in from the tab bar and the view's other sides while
    /// the tabs show, and touches them with the tab bar hidden.
    #[gpui::test]
    async fn the_editor_keeps_border_width_from_the_tab_bar(cx: &mut TestAppContext) {
        let (window, _) = window_with_files(cx, &[("a.txt", "a\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let item = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds("PANE-ITEM").expect("the item")
        };
        prefer("ScintillaPrimaryView", "borderWidth", "0", cx);
        let flush = item(cx);
        prefer("ScintillaPrimaryView", "borderWidth", "10", cx);
        let inset = item(cx);
        let px = gpui::px;
        assert_eq!(
            inset.left() - flush.left(),
            px(10.),
            "{inset:?} in {flush:?}"
        );
        assert_eq!(inset.top() - flush.top(), px(10.));
        assert_eq!(flush.size.width - inset.size.width, px(20.));
        assert_eq!(flush.size.height - inset.size.height, px(20.));
        prefer("TabBar", "hide", "yes", cx);
        cx.update(|_, cx| crate::preferences::apply(cx));
        let hidden = item(cx);
        assert_eq!(hidden.left(), flush.left(), "no gap without tabs");
        assert_eq!(hidden.size.width, flush.size.width);
    }

    /// `multiLine` (`TCS_MULTILINE`, `TabBar.cpp:64`): tabs that do not fit one row wrap onto
    /// the next, every tab in view, where one row scrolls them out of it.
    #[gpui::test]
    async fn the_tabs_wrap_into_rows_with_multi_line(cx: &mut TestAppContext) {
        let files: Vec<(String, &str)> = (0..40)
            .map(|n| (format!("a-rather-long-file-name-{n:02}.txt"), "a\n"))
            .collect();
        let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        let (window, _) = window_with_files(cx, &files).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let tab = |ix: usize, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let selector: &'static str = Box::leak(format!("TAB-{ix}").into());
            cx.debug_bounds(selector).expect("the tab")
        };
        let viewport = cx.update(|window, _| window.viewport_size());
        let (first, last) = (tab(0, cx), tab(39, cx));
        assert_eq!(first.top(), last.top(), "one row");
        assert!(
            first.left() < gpui::px(0.) || last.right() > viewport.width,
            "the row scrolls tabs out of view"
        );
        prefer("TabBar", "multiLine", "yes", cx);
        let (first, last) = (tab(0, cx), tab(39, cx));
        assert!(
            last.top() >= first.bottom(),
            "{last:?} on a row below {first:?}"
        );
        for ix in 0..40 {
            let bounds = tab(ix, cx);
            assert!(
                bounds.left() >= gpui::px(0.) && bounds.right() <= viewport.width,
                "tab {ix} in view: {bounds:?}"
            );
        }
        let rows = cx.debug_bounds("TAB-ROWS").expect("the rows");
        let item = cx.debug_bounds("PANE-ITEM").expect("the item");
        assert!(item.top() >= rows.bottom(), "the editor under every row");
    }

    /// `vertical` (`TCS_VERTICAL`, `TabBar.cpp:58`): the tabs stand in a column on the document's
    /// left, one under another, and the editor fills the rest of the width; the active tab is
    /// scrolled into view. It wins over `multiLine`, as Notepad++'s vertical tabs are multi-line.
    #[gpui::test]
    async fn the_tabs_stand_beside_the_document_with_vertical(cx: &mut TestAppContext) {
        let files: Vec<(String, &str)> = (0..60).map(|n| (format!("f{n:02}.txt"), "a\n")).collect();
        let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        let (window, _) = window_with_files(cx, &files).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let bounds = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds(selector)
        };
        prefer("ScintillaPrimaryView", "borderWidth", "0", cx);
        prefer("TabBar", "multiLine", "yes", cx);
        prefer("TabBar", "vertical", "yes", cx);
        let column = bounds("TAB-COLUMN", cx).expect("the column");
        let item = bounds("PANE-ITEM", cx).expect("the item");
        let (first, second) = (
            bounds("TAB-0", cx).expect("a tab"),
            bounds("TAB-1", cx).expect("a tab"),
        );
        assert!(
            item.left() >= column.right(),
            "{item:?} right of {column:?}"
        );
        assert_eq!(item.top(), column.top(), "side by side");
        assert_eq!(first.left(), second.left(), "one under another");
        assert!(second.top() >= first.bottom());
        let active = bounds("TAB-59", cx).expect("the active tab");
        assert!(
            active.top() >= column.top() && active.bottom() <= column.bottom(),
            "the active tab in view: {active:?} in {column:?}"
        );
    }

    /// A double click at `at`: two presses, the second with a click count of 2.
    fn double_click(at: gpui::Point<gpui::Pixels>, cx: &mut gpui::VisualTestContext) {
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count,
            });
        }
        cx.run_until_parked();
    }

    /// `doubleClick2Close` on a dirty tab is `TCN_TABDELETE` (`TabBar.cpp:1215-1229`), which is
    /// `fileClose` (`NppIO.cpp:1155-1172`): it asks `doSaveOrNot`'s `Save file "<name>" ?`
    /// (`Notepad_plus.cpp:2585-2629`) and never closes the tab unasked. Cancel keeps the tab and
    /// its edit; No closes it without saving.
    #[gpui::test]
    async fn a_double_click_on_a_dirty_tab_asks_before_closing_it(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a\n"), ("b.txt", "b\n")]).await;
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        prefer("TabBar", "doubleClick2Close", "yes", cx);
        let editor = workspace.update(cx, |workspace, cx| {
            workspace
                .active_item_as::<editor::Editor>(cx)
                .expect("an editor")
        });
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| editor.insert("x", window, cx));
        });
        let tab = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds("TAB-1").expect("the dirty tab").center()
        };
        let count =
            |cx: &mut gpui::VisualTestContext| pane.read_with(cx, |pane, _| pane.items_len());
        let at = tab(cx);
        double_click(at, cx);
        let (message, _) = cx.pending_prompt().expect("a question");
        assert_eq!(message, "Save file \"/root/b.txt\" ?");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(count(cx), 2, "Cancel keeps the tab");
        assert!(
            editor.read_with(cx, |editor, cx| editor.buffer().read(cx).is_dirty(cx)),
            "and its edit"
        );

        let at = tab(cx);
        double_click(at, cx);
        assert!(cx.has_pending_prompt(), "asked again");
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(count(cx), 1, "No closes it");
    }

    /// VIEW-TITLE-1: the title is the active document's full path, starred while unsaved, and
    /// its file name alone with `titleBar short`.
    #[gpui::test]
    async fn the_title_follows_title_bar_short(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let path = workspace.read_with(cx, |workspace, cx| {
            let editor = workspace
                .active_item_as::<editor::Editor>(cx)
                .expect("an editor");
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one buffer");
            buffer
                .read(cx)
                .file()
                .and_then(|file| file.as_local())
                .expect("a file")
                .abs_path(cx)
        });
        let shown = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.window_title().unwrap_or_default()
        };
        assert_eq!(shown(cx), format!("{} - Tessera", path.display()));
        let editor = workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_item_as::<editor::Editor>(cx)
                .expect("an editor")
        });
        editor.update_in(cx, |editor, window, cx| editor.insert("x", window, cx));
        assert_eq!(shown(cx), format!("*{} - Tessera", path.display()));
        cx.update(|_, cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change("titleBar", Some("short"), "yes"));
            })
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace
                .active_pane()
                .update(cx, |pane, cx| pane.activate_item(0, true, true, window, cx))
        });
        editor.update_in(cx, |editor, window, cx| editor.insert("y", window, cx));
        assert_eq!(shown(cx), "*a.txt - Tessera");
    }
}
