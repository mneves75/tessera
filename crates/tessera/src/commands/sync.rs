//! View › Zoom › Synchronize Across Views, View › Synchronize Vertical Scrolling and Synchronize
//! Horizontal Scrolling (VIEW-SYNC-1 in docs/spec/03-editing.md): between the main view (a
//! window's first pane) and the sub view (its second).

use std::collections::HashMap;

use editor::{Editor, EditorEvent};
use gpui::{App, BorrowAppContext as _, Context, Entity, Global, Window, WindowId};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &["IDM_VIEW_SYNSCROLLV", "IDM_VIEW_SYNSCROLLH"];

/// The commands here whose handler reaches past the editor: zoom sync changes config.xml's
/// `zoomSync` (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_VIEW_ZOOM_SYNC"];

/// Each window's scroll sync (`SyncInfo`, Notepad_plus.h:406-415): the main view's first visible
/// line minus the sub view's, and the same for columns, while that sync is on.
#[derive(Default)]
struct Sync {
    windows: HashMap<WindowId, Offsets>,
}

#[derive(Default, Clone, Copy)]
struct Offsets {
    line: Option<f64>,
    column: Option<f64>,
}

impl Global for Sync {}

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    // `checkSyncState` (Notepad_plus.cpp:2849-2867): every item needs both views.
    let Some((main, sub)) = views(workspace, cx) else {
        return super::done();
    };
    let id = window.window_handle().window_id();
    match name {
        // NppCommands.cpp:2781-2790. Zed's buffer font size is one setting for every editor, so
        // the views always share their zoom (VIEW-SYNC-1).
        "IDM_VIEW_ZOOM_SYNC" => {
            let on = zoom_sync(cx);
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                preferences.change(
                    "ScintillaPrimaryView",
                    Some("zoomSync"),
                    if on { "no" } else { "yes" },
                );
            });
        }
        // NppCommands.cpp:2792-2808: the first visible lines' difference, kept.
        "IDM_VIEW_SYNSCROLLV" => {
            let difference = position(&main, cx).y.floor() - position(&sub, cx).y.floor();
            let sync = cx.default_global::<Sync>();
            let offsets = sync.windows.entry(id).or_default();
            offsets.line = match offsets.line {
                Some(_) => None,
                None => Some(difference),
            };
        }
        // NppCommands.cpp:2810-2828: the columns' difference, an x offset over a character's
        // width there and Zed's scroll x, in em widths, here.
        "IDM_VIEW_SYNSCROLLH" => {
            let difference = position(&main, cx).x.floor() - position(&sub, cx).x.floor();
            let sync = cx.default_global::<Sync>();
            let offsets = sync.windows.entry(id).or_default();
            offsets.column = match offsets.column {
                Some(_) => None,
                None => Some(difference),
            };
        }
        _ => {}
    }
    crate::menus::refresh(cx);
    super::done()
}

fn zoom_sync(cx: &App) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| {
            preferences
                .config
                .value("ScintillaPrimaryView", Some("zoomSync"))
        })
        == Some("yes")
}

fn position(editor: &Entity<Editor>, cx: &mut App) -> gpui::Point<f64> {
    editor.update(cx, |editor, cx| editor.scroll_position(cx))
}

/// The active editors of the main and the sub view, when both views are there.
fn views(workspace: &Workspace, cx: &App) -> Option<(Entity<Editor>, Entity<Editor>)> {
    let panes = workspace.panes();
    let editor = |index: usize| {
        panes
            .get(index)?
            .read(cx)
            .active_item()?
            .act_as::<Editor>(cx)
    };
    Some((editor(0)?, editor(1)?))
}

/// Every editor's scroll moves the other view's active editor while a sync is on (`doSynScroll`,
/// Notepad_plus.cpp:6494-6560, on `SCN_UPDATEUI`, NppNotification.cpp:591). The move waits for the
/// scrolling editor's update to end, so both editors can be read.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|_: &mut Editor, window, cx: &mut Context<Editor>| {
        let Some(window) = window else { return };
        let this = cx.entity();
        cx.subscribe_in(&this, window, |_, this, event: &EditorEvent, window, cx| {
            if let EditorEvent::ScrollPositionChanged { .. } = event {
                let this = this.clone();
                window.defer(cx, move |window, cx| follow(&this, window, cx));
            }
        })
        .detach();
    })
    .detach();
}

fn follow(this: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(offsets) = cx
        .try_global::<Sync>()
        .and_then(|sync| sync.windows.get(&id).copied())
    else {
        return;
    };
    if offsets.line.is_none() && offsets.column.is_none() {
        return;
    }
    let Some(workspace) = this.read(cx).workspace() else {
        return;
    };
    let Some((main, sub)) = views(workspace.read(cx), cx) else {
        return;
    };
    let (other, sign) = if *this == main {
        (sub, -1.)
    } else if *this == sub {
        (main, 1.)
    } else {
        return;
    };
    let mine = position(this, cx);
    // The other view's own scroll event comes back here and finds nothing to move.
    other.update(cx, |other, cx| {
        let mut target = other.scroll_position(cx);
        if let Some(line) = offsets.line {
            target.y = (mine.y + sign * line).max(0.);
        }
        if let Some(column) = offsets.column {
            target.x = (mine.x + sign * column).max(0.);
        }
        other.set_scroll_position(target, window, cx);
    });
}

/// Synchronize Across Views, Vertical and Horizontal Scrolling: each item's check. Both scroll
/// syncs are off once the window has one view (`checkSyncState`).
pub(crate) fn checks(window: WindowId, cx: &App) -> [bool; 3] {
    let two_views = cx
        .windows()
        .into_iter()
        .find(|handle| handle.window_id() == window)
        .and_then(|handle| handle.downcast::<workspace::MultiWorkspace>())
        .and_then(|handle| handle.read(cx).ok())
        .is_some_and(|multi| multi.workspace().read(cx).panes().len() >= 2);
    if !two_views {
        return [false; 3];
    }
    let offsets = cx
        .try_global::<Sync>()
        .and_then(|sync| sync.windows.get(&window).copied())
        .unwrap_or_default();
    [
        zoom_sync(cx),
        offsets.line.is_some(),
        offsets.column.is_some(),
    ]
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::{MultiWorkspace, Workspace};

    use super::super::file::tests::{run, window_with_files};

    /// `a.txt` in the main view and `b.txt` in the sub view, 300 lines each.
    async fn two_views(
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
        Entity<Editor>,
    ) {
        let lines: String = (0..300)
            .map(|n| format!("{n} {}\n", "x".repeat(400)))
            .collect();
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", &lines), ("b.txt", &lines)]).await;
        cx.dispatch_action(
            window.into(),
            workspace::MoveItemToPaneInDirection {
                direction: workspace::SplitDirection::Right,
                focus: true,
                clone: false,
            },
        );
        cx.run_until_parked();
        let (main, sub) = workspace.read_with(cx, |workspace, cx| {
            let panes = workspace.panes();
            assert_eq!(panes.len(), 2, "two views");
            let editor = |index: usize| {
                panes[index]
                    .read(cx)
                    .active_item()
                    .and_then(|item| item.act_as::<Editor>(cx))
                    .expect("an editor")
            };
            (editor(0), editor(1))
        });
        (window, workspace, main, sub)
    }

    fn scroll(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        x: f64,
        y: f64,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(x, y), window, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn position(cx: &mut TestAppContext, editor: &Entity<Editor>) -> (f64, f64) {
        let point = editor.update(cx, |editor, cx| editor.scroll_position(cx));
        (point.x, point.y)
    }

    fn checks(cx: &mut TestAppContext, window: WindowHandle<MultiWorkspace>) -> [bool; 3] {
        cx.read(|cx| super::checks(window.window_id(), cx))
    }

    /// `IDM_VIEW_SYNSCROLLV` (NppCommands.cpp:2792-2808, `doSynScroll`, Notepad_plus.cpp:6494-6560):
    /// on, the views keep the line offset they had; a scroll of either moves the other by it, in
    /// both directions; off, they scroll alone.
    #[gpui::test]
    async fn vertical_sync_keeps_the_line_offset(cx: &mut TestAppContext) {
        let (window, workspace, main, sub) = two_views(cx).await;
        scroll(cx, window, &main, 0., 10.);
        scroll(cx, window, &sub, 0., 3.);
        run(cx, window, &workspace, "IDM_VIEW_SYNSCROLLV");
        assert_eq!(checks(cx, window), [false, true, false]);
        let shown =
            cx.read(|cx| crate::menus::shown(cx).map(|state| (state.sync, state.two_views)));
        assert_eq!(
            shown,
            Some(([false, true, false], true)),
            "the menu's check"
        );
        scroll(cx, window, &main, 0., 30.);
        assert_eq!(position(cx, &sub).1, 23.);
        scroll(cx, window, &sub, 0., 5.);
        assert_eq!(position(cx, &main).1, 12.);
        run(cx, window, &workspace, "IDM_VIEW_SYNSCROLLV");
        assert_eq!(checks(cx, window), [false; 3]);
        scroll(cx, window, &main, 0., 40.);
        assert_eq!(position(cx, &sub).1, 5.);
    }

    /// `IDM_VIEW_SYNSCROLLH` (NppCommands.cpp:2810-2828): the column offset is kept, and the
    /// lines stay where they are while vertical sync is off.
    #[gpui::test]
    async fn horizontal_sync_keeps_the_column_offset(cx: &mut TestAppContext) {
        let (window, workspace, main, sub) = two_views(cx).await;
        scroll(cx, window, &main, 8., 2.);
        scroll(cx, window, &sub, 2., 6.);
        run(cx, window, &workspace, "IDM_VIEW_SYNSCROLLH");
        assert_eq!(checks(cx, window), [false, false, true]);
        scroll(cx, window, &main, 20., 2.);
        assert_eq!(position(cx, &sub), (14., 6.));
    }

    /// `checkSyncState` (Notepad_plus.cpp:2849-2867): with one view the commands do nothing, and
    /// when the sub view goes, both scroll syncs turn off.
    #[gpui::test]
    async fn sync_needs_two_views(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a\n")]).await;
        run(cx, window, &workspace, "IDM_VIEW_SYNSCROLLV");
        run(cx, window, &workspace, "IDM_VIEW_ZOOM_SYNC");
        assert_eq!(checks(cx, window), [false; 3]);

        let (window, workspace, _, sub) = two_views(cx).await;
        run(cx, window, &workspace, "IDM_VIEW_SYNSCROLLV");
        run(cx, window, &workspace, "IDM_VIEW_SYNSCROLLH");
        assert_eq!(checks(cx, window), [false, true, true]);
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    let pane = workspace.panes()[1].clone();
                    pane.update(cx, |pane, cx| {
                        pane.remove_item(sub.entity_id(), false, true, window, cx)
                    });
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(checks(cx, window), [false; 3]);
    }

    /// `IDM_VIEW_ZOOM_SYNC` (NppCommands.cpp:2781-2790): the check flips, kept in config.xml's
    /// `ScintillaPrimaryView zoomSync`.
    #[gpui::test]
    async fn zoom_sync_flips_and_is_kept(cx: &mut TestAppContext) {
        let (window, workspace, _, _) = two_views(cx).await;
        let kept = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                cx.global::<crate::preferences::Preferences>()
                    .config
                    .value("ScintillaPrimaryView", Some("zoomSync"))
                    .map(str::to_owned)
            })
        };
        assert_eq!(kept(cx).as_deref(), Some("no"));
        run(cx, window, &workspace, "IDM_VIEW_ZOOM_SYNC");
        assert_eq!(checks(cx, window), [true, false, false]);
        assert_eq!(kept(cx).as_deref(), Some("yes"));
        run(cx, window, &workspace, "IDM_VIEW_ZOOM_SYNC");
        assert_eq!(kept(cx).as_deref(), Some("no"));
    }
}
