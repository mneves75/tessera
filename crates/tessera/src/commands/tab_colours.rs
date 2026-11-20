//! View > Tab > Apply Color 1-5 and Remove Color (06-commands, VIEW-TABCOL-1;
//! `NppCommands.cpp:1307-1325`): each tab may hold one of five colours, drawn as Notepad++'s tab
//! bar draws them (`TabBar.cpp:1535-1600`) through the vendored `workspace` and `ui` tint hook,
//! and kept in session.xml's `tabColourId`.

use std::collections::HashMap;

use gpui::{App, Context, EntityId, Global, Hsla, Window};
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

/// Installs the tint every pane asks for when it draws a tab.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(TabColours::default());
    cx.set_global(workspace::TabTint(Box::new(|item, active, cx| {
        tint(item.item_id(), active, cx)
    })));
}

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

/// `TabBar::drawItem` (`TabBar.cpp:1535-1600`): an inactive tab with a colour is filled with its
/// hue as it is; the active one keeps its background and its top bar takes the saturated hue
/// (`getIndividualTabColor`, `Parameters.cpp:9440-9466`). Hues come from the appearance's styles
/// (`initTabCustomColors`, `Parameters.cpp:9361-9426`).
pub(crate) fn tint(item: EntityId, active: bool, cx: &App) -> (Option<Hsla>, Option<Hsla>) {
    let Some(index) = colour(item, cx) else {
        return (None, None);
    };
    let dark = matches!(cx.theme().appearance, theme::Appearance::Dark);
    let files = cx
        .try_global::<crate::themes::Themes>()
        .map(|themes| &themes.files);
    let stylers = files
        .and_then(|files| if dark { &files.dark } else { &files.light }.as_ref())
        .map(|file| &file.stylers);
    let [r, g, b] = tab_colour(tab_hues(stylers, dark)[index], dark, active);
    let colour: Hsla = gpui::rgb(u32::from_be_bytes([0, r, g, b])).into();
    if active {
        (None, Some(colour))
    } else {
        (Some(colour), None)
    }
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

    use gpui::TestAppContext;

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
            cx.set_global(workspace::TabTint(Box::new(move |item, active, cx| {
                let tinted = tint(item.item_id(), active, cx);
                record
                    .lock()
                    .expect("lock")
                    .push((item.item_id(), active, tinted));
                tinted
            })))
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
        assert!(tabs.contains(&(a, true, (None, None))), "{tabs:?}");
        if !dark {
            assert_eq!(
                Hsla::from(gpui::rgb(0xDBF3CB)).to_rgb(),
                fill.to_rgb(),
                "stylers.model.xml:2020"
            );
        }

        let tabs = drawn(1, cx);
        let (_, bar) = expected(true, cx);
        assert!(tabs.contains(&(b, true, (None, Some(bar)))), "{tabs:?}");
        assert!(tabs.contains(&(a, false, (None, None))), "{tabs:?}");

        run(cx, window, &workspace, "IDM_VIEW_TAB_COLOUR_NONE");
        assert_eq!(cx.update(|cx| colour(b, cx)), None);
        let tabs = drawn(1, cx);
        assert!(tabs.contains(&(b, true, (None, None))), "{tabs:?}");

        for name in STAYS_IN {
            assert!(!crate::plugins::PLUGIN_COMMANDS.contains(name), "{name}");
        }
    }
}
