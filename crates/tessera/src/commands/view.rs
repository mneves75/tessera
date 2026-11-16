//! Tessera's handlers for the View menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::ops::Range;

use editor::display_map::Crease;
use editor::{Editor, FoldPlaceholder, MultiBufferOffset, ToPoint as _};
use std::collections::HashSet;

use gpui::{App, BorrowAppContext as _, Context, Global, Window, WindowId};
use language::Point;
use language::language_settings::AllLanguageSettings;
use settings::{Settings as _, SettingsStore, ShowWhitespaceSetting};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_VIEW_ALWAYSONTOP",
    "IDM_VIEW_HIDELINES",
    "IDM_VIEW_IN_FIREFOX",
    "IDM_VIEW_IN_CHROME",
    "IDM_VIEW_IN_EDGE",
    "IDM_VIEW_FULLSCREENTOGGLE",
    "IDM_VIEW_TAB_SPACE",
    "IDM_VIEW_GOTO_START",
    "IDM_VIEW_GOTO_END",
    "IDM_VIEW_UNFOLD_1",
    "IDM_VIEW_UNFOLD_2",
    "IDM_VIEW_UNFOLD_3",
    "IDM_VIEW_UNFOLD_4",
    "IDM_VIEW_UNFOLD_5",
    "IDM_VIEW_UNFOLD_6",
    "IDM_VIEW_UNFOLD_7",
    "IDM_VIEW_UNFOLD_8",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match name {
        "IDM_VIEW_ALWAYSONTOP" => toggle_always_on_top(window, cx),
        // NppCommands.cpp:2758-2762
        "IDM_VIEW_HIDELINES" => {
            if let Some(editor) = workspace.active_item_as::<Editor>(cx) {
                editor.update(cx, |editor, cx| hide_lines(editor, window, cx));
            }
        }
        "IDM_VIEW_IN_FIREFOX" | "IDM_VIEW_IN_CHROME" | "IDM_VIEW_IN_EDGE" => {
            super::run::view_in_browser(name, workspace, window, cx, &super::run::System)
        }
        // NppCommands.cpp:2477: Notepad++'s borderless maximised window; on macOS the window's
        // own full screen space.
        "IDM_VIEW_FULLSCREENTOGGLE" => window.toggle_fullscreen(),
        "IDM_VIEW_TAB_SPACE" => toggle_space_and_tab(cx),
        "IDM_VIEW_GOTO_START" => move_active_tab(false, workspace, window, cx),
        "IDM_VIEW_GOTO_END" => move_active_tab(true, workspace, window, cx),
        _ => {
            if let Some(level) = name
                .strip_prefix("IDM_VIEW_UNFOLD_")
                .and_then(|level| level.parse().ok())
                && let Some(editor) = workspace.active_item_as::<Editor>(cx)
            {
                editor.update(cx, |editor, cx| unfold_level(level, editor, window, cx));
            }
        }
    }
}

/// NppCommands.cpp:2568: shows spaces and tabs in every view, or stops showing them. Zed's
/// `show_whitespaces` is set in the user layer, which Tessera does not read from a file, so the
/// choice lasts the session (M7 persists it in `config.xml`). Off hides whitespace entirely, as
/// `showWSAndTab(false)` sets `SCWS_INVISIBLE` (ScintillaEditView.h:420).
fn toggle_space_and_tab(cx: &mut gpui::App) {
    let shown = AllLanguageSettings::get_global(cx)
        .defaults
        .show_whitespaces
        == ShowWhitespaceSetting::All;
    cx.update_global::<SettingsStore, _>(|store, cx| {
        let mut user = store.raw_user_settings().cloned().unwrap_or_default();
        user.content.project.all_languages.defaults.show_whitespaces = Some(if shown {
            ShowWhitespaceSetting::None
        } else {
            ShowWhitespaceSetting::All
        });
        match serde_json::to_string(&user) {
            Ok(json) => {
                if let Some(error) = store.set_user_settings(&json, cx).parse_error() {
                    log::error!("Show Space and Tab: {error}");
                }
            }
            Err(error) => log::error!("Show Space and Tab: {error}"),
        }
    });
}

/// NppCommands.cpp:3535, 3539 (`TabBarPlus::tabToStart`/`tabToEnd`, TabBar.cpp:486): the active
/// tab moves to the start or end of its group; a pinned tab never passes an unpinned one
/// (`exchangeTabItemData` refuses, TabBar.cpp:1892). It stays active.
fn move_active_tab(
    to_end: bool,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let pane = workspace.active_pane().clone();
    let (item, index) = {
        let pane = pane.read(cx);
        let Some(item) = pane.active_item() else {
            return;
        };
        let pinned = pane.pinned_count();
        let index = match (pane.active_item_index() < pinned, to_end) {
            (true, false) => 0,
            (true, true) => pinned - 1,
            (false, false) => pinned,
            (false, true) => pane.items_len() - 1,
        };
        (item.item_id(), index)
    };
    workspace::move_item(&pane, &pane, item, index, true, window, cx);
}

/// NppCommands.cpp:2464 (`ScintillaEditView::foldLevel`, ScintillaEditView.cpp:2583): every
/// folded header at `level` (1 is the outermost) is expanded; deeper and outer folds stay as
/// they are. The headers are Zed's creases, walked as its `fold_at_level` walks them
/// (editor/src/fold.rs:746). Zed reports no indentation crease for a folded row, so the walk runs
/// with every fold opened, and every fold but the expanded ones is then put back.
fn unfold_level(level: u32, editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let display = editor.display_snapshot(cx);
    let buffer = display.buffer_snapshot();
    let folds: Vec<(Range<Point>, FoldPlaceholder)> = display
        .folds_in_range(MultiBufferOffset(0)..buffer.len())
        .map(|fold| {
            let range = fold.range.start.to_point(buffer)..fold.range.end.to_point(buffer);
            (range, fold.placeholder.clone())
        })
        .collect();
    if folds.is_empty() {
        return;
    }
    let ranges: Vec<Range<Point>> = folds.iter().map(|(range, _)| range.clone()).collect();
    editor.unfold_ranges(&ranges, true, false, cx);

    let display = editor.display_snapshot(cx);
    let max = display.buffer_snapshot().max_row();
    // `MultiBufferRow` is not re-exported by `editor`; its field is public.
    let row = |number: u32| {
        let mut row = max;
        row.0 = number;
        row
    };
    let mut headers = Vec::new();
    let mut stack = vec![(0, max.0, 1)];
    while let Some((mut start, end, depth)) = stack.pop() {
        while start < end {
            let Some(crease) = display.crease_for_buffer_row(row(start)) else {
                start += 1;
                continue;
            };
            let range = crease.range().clone();
            if depth < level {
                stack.push((range.start.row + 1, range.end.row, depth + 1));
            } else if depth == level {
                headers.push(range.clone());
            }
            start = (start + 1).max(range.end.row);
        }
    }
    let kept = folds
        .into_iter()
        .filter(|(range, _)| !headers.contains(range))
        .map(|(range, placeholder)| Crease::simple(range, placeholder))
        .collect();
    editor.fold_creases(kept, false, window, cx);
}

/// `ScintillaEditView::hideLines` (ScintillaEditView.cpp:4126-4148): the main selection's lines,
/// never the document's first or last, folded from the end of the line above, so that line shows
/// the fold's placeholder as Notepad++'s margin shows its hidden-lines arrows. Notepad++ hides
/// with markers of its own, which Unfold All leaves hidden; Zed has only folds, so Unfold All
/// shows these lines again (map.md, the Hide Lines row).
fn hide_lines(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let snapshot = editor.display_snapshot(cx);
    let selection = editor.selections.newest::<Point>(&snapshot);
    let buffer = snapshot.buffer_snapshot();
    let line_count = buffer.max_point().row as usize + 1;
    let Some((first, last)) = npp_core::view::hidden_lines(
        selection.start.row as usize,
        selection.end.row as usize,
        line_count,
    ) else {
        return;
    };
    let line_end = |row: usize| {
        let row = row as u32;
        buffer.clip_point(Point::new(row, u32::MAX), text::Bias::Left)
    };
    let range = line_end(first - 1)..line_end(last);
    editor.fold_ranges(vec![range], true, window, cx);
}

/// The windows Always on Top is set for.
#[derive(Default)]
struct AlwaysOnTop(HashSet<WindowId>);

impl Global for AlwaysOnTop {}

pub(crate) fn always_on_top(window: WindowId, cx: &App) -> bool {
    cx.try_global::<AlwaysOnTop>()
        .is_some_and(|on_top| on_top.0.contains(&window))
}

/// NppCommands.cpp:2412-2418: the item's check flips, and the window becomes `HWND_TOPMOST` or
/// stops being it; here `NSFloatingWindowLevel` (3) or `NSNormalWindowLevel` (0), the levels
/// GPUI's own floating windows use (`Z/gpui_macos/src/window.rs:87-93`).
fn toggle_always_on_top(window: &mut Window, cx: &mut Context<Workspace>) {
    let id = window.window_handle().window_id();
    let on = cx.update_default_global(|on_top: &mut AlwaysOnTop, _| {
        let on = !on_top.0.remove(&id);
        if on {
            on_top.0.insert(id);
        }
        on
    });
    set_window_level(window, if on { 3 } else { 0 });
    crate::menus::refresh(cx);
}

/// `-[NSWindow setLevel:]` on the window behind GPUI's AppKit view; nothing on a platform
/// without one, such as GPUI's test platform.
fn set_window_level(window: &Window, level: isize) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: the view is GPUI's live NSView for `window`, on the main thread.
    unsafe {
        let view = handle.ns_view.as_ptr().cast::<AnyObject>();
        let ns_window: *mut AnyObject = msg_send![view, window];
        if let Some(ns_window) = ns_window.as_ref() {
            let _: () = msg_send![ns_window, setLevel: level];
        }
    }
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::TestAppContext;
    use language::language_settings::AllLanguageSettings;
    use settings::{Settings as _, ShowWhitespaceSetting};

    use super::super::file::tests::{active_editor, run, tabs, window_with_files};

    /// Always on Top toggles its check mark and the window's level, per window
    /// (NppCommands.cpp:2412-2418). The test platform has no NSWindow, so the level itself is not
    /// observed here.
    #[gpui::test]
    async fn always_on_top_toggles_its_check_mark(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[]).await;
        let shown = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.read(|cx| crate::menus::shown(cx).map(|state| state.always_on_top))
        };
        run(cx, window, &workspace, "IDM_VIEW_ALWAYSONTOP");
        assert_eq!(shown(cx), Some(true));
        run(cx, window, &workspace, "IDM_VIEW_ALWAYSONTOP");
        assert_eq!(shown(cx), Some(false));
    }

    #[gpui::test]
    async fn full_screen_toggles_the_window(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[]).await;
        let full = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, _| window.is_fullscreen())
                .expect("window")
        };
        assert!(!full(cx));
        run(cx, window, &workspace, "IDM_VIEW_FULLSCREENTOGGLE");
        assert!(full(cx));
        run(cx, window, &workspace, "IDM_VIEW_FULLSCREENTOGGLE");
        assert!(!full(cx));
    }

    #[gpui::test]
    async fn show_space_and_tab_toggles_whitespace(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[]).await;
        let shown = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                AllLanguageSettings::get_global(cx)
                    .defaults
                    .show_whitespaces
            })
        };
        assert_eq!(shown(cx), ShowWhitespaceSetting::None);
        run(cx, window, &workspace, "IDM_VIEW_TAB_SPACE");
        assert_eq!(shown(cx), ShowWhitespaceSetting::All);
        // Off is SCWS_INVISIBLE (ScintillaEditView.h:420): no whitespace shown, even selected.
        run(cx, window, &workspace, "IDM_VIEW_TAB_SPACE");
        assert_eq!(shown(cx), ShowWhitespaceSetting::None);
        run(cx, window, &workspace, "IDM_VIEW_TAB_SPACE");
        assert_eq!(shown(cx), ShowWhitespaceSetting::All);
    }

    /// TabBar.cpp:486: the active tab moves to its group's edge and stays active; a pinned tab
    /// stays among the pinned ones.
    #[gpui::test]
    async fn move_to_start_and_end_keep_pinned_tabs_first(cx: &mut TestAppContext) {
        let files = [
            ("a.txt", "a"),
            ("b.txt", "b"),
            ("c.txt", "c"),
            ("d.txt", "d"),
        ];
        let (window, workspace) = window_with_files(cx, &files).await;
        let activate = |cx: &mut TestAppContext, index: usize| {
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.active_pane().update(cx, |pane, cx| {
                            pane.activate_item(index, true, true, window, cx)
                        })
                    })
                })
                .expect("window");
        };
        let active = |cx: &mut TestAppContext| {
            active_editor(cx, &workspace).read_with(cx, |editor: &Editor, cx| editor.text(cx))
        };
        activate(cx, 2);
        run(cx, window, &workspace, "IDM_VIEW_GOTO_START");
        assert_eq!(tabs(cx, &workspace), ["c.txt", "a.txt", "b.txt", "d.txt"]);
        assert_eq!(active(cx), "c");
        run(cx, window, &workspace, "IDM_VIEW_GOTO_END");
        assert_eq!(tabs(cx, &workspace), ["a.txt", "b.txt", "d.txt", "c.txt"]);
        assert_eq!(active(cx), "c");

        // Pin a.txt and b.txt; d.txt cannot go before them, b.txt cannot go after them.
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.active_pane().update(cx, |pane, cx| {
                        pane.activate_item(0, true, true, window, cx);
                        pane.set_pinned_count(2);
                    })
                })
            })
            .expect("window");
        activate(cx, 2);
        run(cx, window, &workspace, "IDM_VIEW_GOTO_START");
        assert_eq!(tabs(cx, &workspace), ["a.txt", "b.txt", "d.txt", "c.txt"]);
        activate(cx, 1);
        run(cx, window, &workspace, "IDM_VIEW_GOTO_END");
        assert_eq!(tabs(cx, &workspace), ["a.txt", "b.txt", "d.txt", "c.txt"]);
        activate(cx, 1);
        run(cx, window, &workspace, "IDM_VIEW_GOTO_START");
        assert_eq!(tabs(cx, &workspace), ["b.txt", "a.txt", "d.txt", "c.txt"]);
        assert_eq!(active(cx), "b");
    }

    /// Hide Lines hides the selected lines but never the first or the last
    /// (ScintillaEditView.cpp:4126-4148).
    #[gpui::test]
    async fn hide_lines_hides_the_selected_lines_but_the_edges(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("h.txt", "a\nb\nc\nd\ne")]).await;
        let editor = active_editor(cx, &workspace);
        let select = |range: std::ops::Range<usize>, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([editor::MultiBufferOffset(range.start)
                                ..editor::MultiBufferOffset(range.end)])
                        })
                    })
                })
                .expect("window");
        };
        let shown = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, _, cx| {
                    editor.update(cx, |editor, cx| editor.display_text(cx))
                })
                .expect("window")
        };
        // "b" alone goes.
        select(2..3, cx);
        run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        let text = shown(cx);
        assert!(!text.contains('b') && text.contains("c\nd\ne"), "{text:?}");
        // Everything selected: lines 1 to 3 go; "a" and "e" stay.
        select(0..9, cx);
        run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        let text = shown(cx);
        assert!(text.starts_with('a') && text.ends_with("\ne"), "{text:?}");
        assert!(
            !text.contains('b') && !text.contains('c') && !text.contains('d'),
            "{text:?}"
        );
    }

    const NESTED: &str = "a\n    b\n        c\n    d\n        e\nf";

    /// ScintillaEditView.cpp:2583: Unfold Level N expands the folded headers at level N only.
    #[gpui::test]
    async fn unfold_level_opens_one_level_and_keeps_the_others(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("n.txt", NESTED)]).await;
        let editor = active_editor(cx, &workspace);
        let shown = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, _, cx| {
                    editor.update(cx, |editor, cx| editor.display_text(cx))
                })
                .expect("window")
        };
        let fold_all = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    // Every header contracted, as Notepad++'s Fold All leaves them.
                    editor.update(cx, |editor, cx| {
                        editor.fold_at_level_2(&editor::actions::FoldAtLevel2, window, cx);
                        editor.fold_at_level_1(&editor::actions::FoldAtLevel1, window, cx);
                    })
                })
                .expect("window");
        };
        fold_all(cx);
        let folded = shown(cx);
        assert!(!folded.contains('b'), "{folded:?}");

        // Level 1 opens `a`; `b` and `d` stay folded.
        run(cx, window, &workspace, "IDM_VIEW_UNFOLD_1");
        let text = shown(cx);
        assert!(text.contains('b') && text.contains('d'), "{text:?}");
        assert!(!text.contains('c') && !text.contains('e'), "{text:?}");
        run(cx, window, &workspace, "IDM_VIEW_UNFOLD_2");
        assert_eq!(shown(cx), NESTED);

        // Level 2 under a folded level 1: nothing shows until level 1 opens, then all of it.
        fold_all(cx);
        run(cx, window, &workspace, "IDM_VIEW_UNFOLD_2");
        assert_eq!(shown(cx), folded);
        run(cx, window, &workspace, "IDM_VIEW_UNFOLD_1");
        assert_eq!(shown(cx), NESTED);

        // A level with no folded header changes nothing.
        fold_all(cx);
        run(cx, window, &workspace, "IDM_VIEW_UNFOLD_8");
        assert_eq!(shown(cx), folded);
    }
}
