//! Tessera's handlers for the View menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::ops::Range;

use editor::display_map::Crease;
use editor::{Editor, FoldPlaceholder, MultiBufferOffset, ToPoint as _};
use std::collections::{HashMap, HashSet};

use futures::FutureExt as _;
use gpui::{App, BorrowAppContext as _, Context, Focusable as _, Global, Window, WindowId};
use language::Point;
use language::language_settings::AllLanguageSettings;
use settings::{Settings as _, SettingsStore, ShowWhitespaceSetting};
use workspace::{Pane, StatusBarSettings, TabBarSettings, ToggleZoom, Workspace};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_VIEW_ALWAYSONTOP",
    "IDM_VIEW_POSTIT",
    "IDM_VIEW_DISTRACTIONFREE",
    "IDM_VIEW_FULLSCREENTOGGLE",
    "IDM_VIEW_TAB_SPACE",
    "IDM_VIEW_INDENT_GUIDE",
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
    "IDM_VIEW_FUNC_LIST",
    "IDM_VIEW_DOCLIST",
    "IDM_VIEW_DOC_MAP",
    "IDM_VIEW_GOTO_ANOTHER_VIEW",
    "IDM_VIEW_CLONE_TO_ANOTHER_VIEW",
    "IDM_EDIT_RTL",
    "IDM_EDIT_LTR",
];

/// The commands here whose handler reaches past the editor: a browser, and the file's dates on disk (Summary), a folder's listing (Folder as Workspace) and the `.workspace` files (Project Panels) (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_VIEW_IN_FIREFOX",
    "IDM_VIEW_IN_CHROME",
    "IDM_VIEW_IN_EDGE",
    "IDM_VIEW_IN_IE",
    "IDM_VIEW_SUMMARY",
    "IDM_VIEW_FILEBROWSER",
    "IDM_VIEW_PROJECT_PANEL_1",
    "IDM_VIEW_PROJECT_PANEL_2",
    "IDM_VIEW_PROJECT_PANEL_3",
];

/// Performs `name`; every command here is done when it returns.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    use crate::panels::{document_list::DocumentListPanel, function_list::FunctionListPanel};
    // Each panel command shows its panel when hidden and hides it when shown.
    match name {
        "IDM_VIEW_SUMMARY" => return summary(workspace, window, cx),
        "IDM_VIEW_GOTO_ANOTHER_VIEW" => return to_other_view(false, workspace, window, cx),
        "IDM_VIEW_CLONE_TO_ANOTHER_VIEW" => return to_other_view(true, workspace, window, cx),
        "IDM_EDIT_RTL" | "IDM_EDIT_LTR" => {
            set_text_direction(name == "IDM_EDIT_RTL", workspace, cx);
        }
        // NppCommands.cpp:1288-1303
        "IDM_VIEW_FUNC_LIST" => crate::panels::toggle::<FunctionListPanel>(workspace, window, cx),
        // NppCommands.cpp:1146-1166
        "IDM_VIEW_DOCLIST" => crate::panels::toggle::<DocumentListPanel>(workspace, window, cx),
        // NppCommands.cpp:1249-1269
        "IDM_VIEW_DOC_MAP" => crate::panels::document_map::toggle(cx),
        // NppCommands.cpp:1211-1247
        "IDM_VIEW_FILEBROWSER" => crate::panels::folder_workspace::toggle(workspace, window, cx),
        // NppCommands.cpp:1168-1198
        "IDM_VIEW_PROJECT_PANEL_1" => crate::panels::project::toggle::<1>(workspace, window, cx),
        "IDM_VIEW_PROJECT_PANEL_2" => crate::panels::project::toggle::<2>(workspace, window, cx),
        "IDM_VIEW_PROJECT_PANEL_3" => crate::panels::project::toggle::<3>(workspace, window, cx),
        _ => perform(name, workspace, window, cx),
    }
    super::done()
}

/// NppCommands.cpp:4096–4116 changes direction for the active document's views.
fn set_text_direction(rtl: bool, workspace: &Workspace, cx: &mut App) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some(documents) = crate::documents::global(cx) else {
        return;
    };
    let id = buffer.entity_id();
    match documents.rtl(id) {
        Some(current) if current == rtl => crate::find_window::beep(cx),
        Some(_) => {
            let _ = documents.set_rtl(id, rtl, cx);
        }
        None => {}
    }
}

/// The clones still making a workspace's sub view (`split_and_clone` adds the pane only once the
/// clone is made), by workspace.
#[derive(Default)]
struct PendingSplits(HashMap<gpui::EntityId, futures::future::Shared<gpui::Task<()>>>);

impl Global for PendingSplits {}

/// View › Move to Other View and Clone to Other View (`Notepad_plus::docGotoAnotherEditView`,
/// `Notepad_plus.cpp:5178-5260`, VIEW-MOVE-1): the active document goes to `otherView()`
/// (`Notepad_plus.cpp:5196`), the sub view from the main view and the main view from the sub
/// view, so there are never more than two. The sub view is made when hidden. Where the other view
/// already shows the document, that tab is activated (`:5197-5201`) and a Move closes the source
/// tab only. Done once the document is in the other view: a clone is made in a task.
fn to_other_view(
    clone: bool,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    // A clone that is still making the sub view: this request waits for it and runs against the
    // two views it leaves, as Notepad++ runs them one after the other.
    let id = cx.entity_id();
    if let Some(pending) = cx
        .try_global::<PendingSplits>()
        .and_then(|pending| pending.0.get(&id).cloned())
    {
        return cx.spawn_in(window, async move |workspace, cx| {
            pending.await;
            workspace
                .update_in(cx, |workspace, window, cx| {
                    to_other_view(clone, workspace, window, cx)
                })?
                .await
        });
    }
    let source = workspace.active_pane().clone();
    let Some(item) = source.read(cx).active_item() else {
        return super::done();
    };
    if clone && !item.can_split(cx) {
        return super::done();
    }
    // A pinned document arrives as the other view's last pinned tab (`Notepad_plus.cpp:5244-5249`),
    // also in a view this command makes (`:5222-5226`).
    let pinned = source
        .read(cx)
        .index_for_item(item.as_ref())
        .is_some_and(|index| index < source.read(cx).pinned_count());
    let Some(destination) = workspace
        .panes()
        .iter()
        .find(|pane| **pane != source)
        .cloned()
    else {
        let pin = move |pane: &gpui::Entity<Pane>, cx: &mut App| {
            if pinned {
                pane.update(cx, |pane, _| pane.set_pinned_count(1));
            }
        };
        if clone {
            let split =
                workspace.split_and_clone(source, crate::menus::split_direction(cx), window, cx);
            let split = cx
                .spawn(async move |_, cx| {
                    let made = split.await;
                    cx.update(|cx| {
                        if let Some(pane) = made {
                            pin(&pane, cx);
                        }
                        cx.default_global::<PendingSplits>().0.remove(&id);
                    });
                })
                .shared();
            cx.default_global::<PendingSplits>()
                .0
                .insert(id, split.clone());
            return cx.spawn(async move |_, _| {
                split.await;
                Ok(())
            });
        }
        // A view's only tab stays when the other view is hidden (`Notepad_plus.cpp:5182-5189`).
        if source.read(cx).items_len() > 1 {
            workspace.split_and_move(
                source.clone(),
                crate::menus::split_direction(cx),
                window,
                cx,
            );
            if let Some(made) = workspace.panes().iter().find(|pane| **pane != source) {
                pin(made, cx);
            }
        }
        return super::done();
    };
    let buffer = |item: &dyn workspace::item::ItemHandle, cx: &App| {
        item.act_as::<Editor>(cx)
            .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
            .map(|buffer| buffer.entity_id())
    };
    let shown = buffer(item.as_ref(), cx).and_then(|wanted| {
        destination
            .read(cx)
            .items()
            .position(|other| buffer(other.as_ref(), cx) == Some(wanted))
    });
    if let Some(index) = shown {
        destination.update(cx, |pane, cx| {
            pane.activate_item(index, true, true, window, cx)
        });
        window.focus(&destination.focus_handle(cx), cx);
        if !clone {
            source.update(cx, |pane, cx| {
                pane.remove_item(item.item_id(), false, true, window, cx)
            });
        }
        return super::done();
    }
    let arrive = move |pane: &workspace::Pane| {
        if pinned {
            pane.pinned_count()
        } else {
            pane.items_len()
        }
    };
    if !clone {
        let at = arrive(destination.read(cx));
        workspace::move_item(&source, &destination, item.item_id(), at, true, window, cx);
        if pinned {
            destination.update(cx, |pane, _| pane.set_pinned_count(at + 1));
        }
        return super::done();
    }
    let made = item.clone_on_split(workspace.database_id(), window, cx);
    let destination = destination.downgrade();
    cx.spawn_in(window, async move |_, cx| {
        let Some(made) = made.await else {
            return Ok(());
        };
        destination.update_in(cx, |pane, window, cx| {
            let at = arrive(pane);
            pane.add_item(made, true, true, Some(at), window, cx);
            if pinned {
                pane.set_pinned_count(at + 1);
            }
        })
    })
}

/// View › Summary... (`NppCommands.cpp:2831-2906`, VIEW-SUM-1): an alert titled "Summary" with the
/// active document's counts; done when it is answered.
fn summary(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(text) = summary_text(&editor, super::edit::commafy, cx) else {
        return super::done();
    };
    let answer = window.prompt(gpui::PromptLevel::Info, "Summary", Some(&text), &["OK"], cx);
    cx.spawn(async move |_, _| {
        answer.await.ok();
        Ok(())
    })
}

/// The Summary's text for `editor`'s document, counted over the bytes Scintilla would hold: each
/// break as it really ends, from M1's registry, in the document's Unicode mode
/// (`npp_core::summary`). The path and times come from the file on disk, only when there is one.
fn summary_text(
    editor: &gpui::Entity<Editor>,
    commafy: impl Fn(usize) -> String,
    cx: &mut App,
) -> Option<String> {
    let (selections, buffer) = editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let snapshot = editor.display_snapshot(cx);
        let mut selections = editor.selections.all::<MultiBufferOffset>(&snapshot);
        // Scintilla's order: creation order, the main (newest) one last (Selection.cxx:490).
        selections.sort_by_key(|selection| selection.id);
        let selections: Vec<_> = selections
            .iter()
            .map(|selection| (selection.start.0, selection.end.0))
            .collect();
        Some((selections, buffer))
    })?;
    let (mode, eol, view, to_view) = super::document_view(&buffer, cx);
    let selections: Vec<_> = selections
        .into_iter()
        .map(|(start, end)| (to_view(start), to_view(end)))
        .collect();
    let counts = npp_core::summary::counts(&view, mode, eol, &selections);
    let path = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx));
    let on_disk = path.and_then(|path| {
        let metadata = std::fs::metadata(&path).ok()?;
        let time = |time: std::io::Result<std::time::SystemTime>| {
            time.map(super::edit::file_time).unwrap_or_default()
        };
        Some((
            path.to_string_lossy().into_owned(),
            time(metadata.created()),
            time(metadata.modified()),
        ))
    });
    let file = on_disk
        .as_ref()
        .map(|(path, created, modified)| (path.as_str(), created.as_str(), modified.as_str()));
    Some(npp_core::summary::text(file, &counts, commafy))
}

fn perform(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match name {
        "IDM_VIEW_ALWAYSONTOP" => toggle_always_on_top(window, cx),
        // NppCommands.cpp:2484-2489: not while Distraction Free is on.
        "IDM_VIEW_POSTIT" => {
            if !distraction_free(window, cx) {
                toggle_post_it(workspace, window, cx)
            }
        }
        "IDM_VIEW_DISTRACTIONFREE" => toggle_distraction_free(workspace, window, cx),
        "IDM_VIEW_IN_FIREFOX" | "IDM_VIEW_IN_CHROME" | "IDM_VIEW_IN_EDGE" | "IDM_VIEW_IN_IE" => {
            super::run::view_in_browser(name, workspace, window, cx, &super::run::System)
        }
        // NppCommands.cpp:2477-2482: Notepad++'s borderless maximised window; on macOS the
        // window's own full screen space. Not while Distraction Free is on.
        "IDM_VIEW_FULLSCREENTOGGLE" => {
            if !distraction_free(window, cx) {
                window.toggle_fullscreen()
            }
        }
        "IDM_VIEW_TAB_SPACE" => {
            show_space_and_tab(!space_and_tab_shown(cx), cx);
            crate::menus::refresh(cx);
        }
        "IDM_VIEW_INDENT_GUIDE" => toggle_indent_guides(cx),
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

/// Whether View › Show Symbol › Show Space and Tab is on.
pub(super) fn space_and_tab_shown(cx: &App) -> bool {
    AllLanguageSettings::get_global(cx)
        .defaults
        .show_whitespaces
        == ShowWhitespaceSetting::All
}

/// NppCommands.cpp:2568: shows spaces and tabs in every view, or stops showing them, kept in
/// `config.xml`'s `whiteSpaceShow` (`Parameters.cpp:7310`), which `preferences` maps to Zed's
/// `show_whitespaces`.
pub(super) fn show_space_and_tab(shown: bool, cx: &mut App) {
    crate::preferences::set_view_field("whiteSpaceShow", if shown { "show" } else { "hide" }, cx);
}

/// View › Show Symbol › Show Indent Guide (NppCommands.cpp:2709-2718): every view shows or hides
/// the guides, kept in `indentGuideLine` (`Parameters.cpp:7214`), which `preferences` maps to
/// Zed's `indent_guides.enabled`.
fn toggle_indent_guides(cx: &mut App) {
    let shown = crate::preferences::view_field("indentGuideLine", cx) == "show";
    crate::preferences::set_view_field("indentGuideLine", if shown { "hide" } else { "show" }, cx);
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

/// A window's Post-It state (`_beforeSpecialView`, Notepad_plus.h), kept per window.
#[derive(Default, Clone, Copy)]
struct Special {
    post_it: bool,
    /// Always on Top was on when Post-It began (Notepad_plus.cpp:6308).
    was_on_top: bool,
    distraction_free: Option<BeforeDistractionFree>,
}

/// What Distraction Free changes besides full screen and Post-It (Notepad_plus.cpp:6447-6478).
#[derive(Clone, Copy)]
struct BeforeDistractionFree {
    zoomed: bool,
    centered: bool,
}

fn distraction_free(window: &Window, cx: &App) -> bool {
    special(window.window_handle().window_id(), cx)
        .distraction_free
        .is_some()
}

/// NppCommands.cpp:2491-2496 and `distractionFreeToggle` (Notepad_plus.cpp:6412-6484): full
/// screen, Post-It, the active view alone (Notepad++ hides the other view and the docked panels;
/// Zed's zoom of the active pane does both) and padding on both sides (Zed's centered layout).
/// It starts only when neither full screen nor Post-It is on. Notepad++ leaves only when all
/// three are still on; a macOS window can leave full screen by its own button, so Tessera leaves
/// Distraction Free whenever it is on, and leaves full screen only if the window is still in it.
fn toggle_distraction_free(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let id = window.window_handle().window_id();
    let state = special(id, cx);
    let pane = workspace.active_pane().clone();
    match state.distraction_free {
        Some(before) => {
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            set_distraction_free(id, None, cx);
            toggle_post_it(workspace, window, cx);
            if !before.zoomed && pane.read(cx).is_zoomed() {
                pane.update(cx, |pane, cx| pane.toggle_zoom(&ToggleZoom, window, cx));
            }
            workspace.centered_layout = before.centered;
        }
        None if !state.post_it && !window.is_fullscreen() => {
            let before = BeforeDistractionFree {
                zoomed: pane.read(cx).is_zoomed(),
                centered: workspace.centered_layout,
            };
            window.toggle_fullscreen();
            toggle_post_it(workspace, window, cx);
            set_distraction_free(id, Some(before), cx);
            if !before.zoomed {
                pane.update(cx, |pane, cx| pane.toggle_zoom(&ToggleZoom, window, cx));
            }
            workspace.centered_layout = true;
        }
        None => return,
    }
    cx.notify();
}

fn set_distraction_free(window: WindowId, before: Option<BeforeDistractionFree>, cx: &mut App) {
    cx.update_default_global(|views: &mut SpecialViews, _| {
        views.0.entry(window).or_default().distraction_free = before;
    });
}

#[derive(Default)]
struct SpecialViews(HashMap<WindowId, Special>);

impl Global for SpecialViews {}

fn special(window: WindowId, cx: &App) -> Special {
    cx.try_global::<SpecialViews>()
        .and_then(|views| views.0.get(&window).copied())
        .unwrap_or_default()
}

pub(crate) fn post_it(window: WindowId, cx: &App) -> bool {
    special(window, cx).post_it
}

/// Each pane's tab bar: hidden in a Post-It window or by `-notabbar`, else as Zed's setting
/// says. Installed on every pane by [`init`].
pub(crate) fn shows_tab_bar(window: &Window, cx: &App) -> bool {
    !post_it(window.window_handle().window_id(), cx)
        && !super::launch_flags::flags(cx).is_some_and(|line| line.no_tab_bar)
        && TabBarSettings::get_global(cx).show
}

/// Gives every pane Post-It's tab bar rule, and forgets a window's view state when it closes.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|pane: &mut Pane, _, _| {
        pane.set_should_display_tab_bar(|window, cx| shows_tab_bar(window, cx));
    })
    .detach();
    cx.on_window_closed(forget_window).detach();
}

/// A closed window drops its Post-It, Distraction Free and Always on Top state. If it was in
/// Post-It, the status bar comes back unless another window is still in it.
fn forget_window(cx: &mut App, window: WindowId) {
    if let Some(on_top) = cx.try_global::<AlwaysOnTop>()
        && on_top.0.contains(&window)
    {
        cx.update_global(|on_top: &mut AlwaysOnTop, _| on_top.0.remove(&window));
    }
    let Some(views) = cx.try_global::<SpecialViews>() else {
        return;
    };
    if !views.0.contains_key(&window) {
        return;
    }
    let was_post_it = cx.update_global(|views: &mut SpecialViews, _| {
        views
            .0
            .remove(&window)
            .is_some_and(|special| special.post_it)
    });
    if was_post_it {
        let any_post_it = cx.global::<SpecialViews>().0.values().any(|s| s.post_it);
        set_status_bar(!any_post_it && crate::preferences::status_bar_shown(cx), cx);
    }
}

/// NppCommands.cpp:2484-2489 and `postItToggle` (Notepad_plus.cpp:6298-6409): the status bar and
/// tab bar hide and the window goes on top; leaving gives them back, and turns Always on Top off
/// only when it was off before. Notepad++ also hides its menu and caption (`WS_POPUP`) and shows
/// a restore button; Tessera keeps the title bar, and the macOS menu bar stays, since AppKit hides
/// it outside full screen only together with the Dock (Kiosk Mode tech note), so no restore
/// button is needed. Zed's status bar is one setting for the app: it is hidden while any window
/// is in Post-It.
fn toggle_post_it(workspace: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let id = window.window_handle().window_id();
    let mut state = special(id, cx);
    if !state.post_it {
        state.was_on_top = always_on_top(id, cx);
    }
    state.post_it = !state.post_it;
    cx.update_default_global(|views: &mut SpecialViews, _| views.0.insert(id, state));
    if !state.was_on_top {
        toggle_always_on_top(window, cx);
    }
    let any_post_it = cx
        .global::<SpecialViews>()
        .0
        .values()
        .any(|special| special.post_it);
    set_status_bar(!any_post_it && crate::preferences::status_bar_shown(cx), cx);
    for pane in workspace.panes() {
        pane.update(cx, |_, cx| cx.notify());
    }
}

/// Zed's `status_bar.show`, in the user layer as `toggle_space_and_tab` writes it.
fn set_status_bar(show: bool, cx: &mut App) {
    if StatusBarSettings::get_global(cx).show == show {
        return;
    }
    cx.update_global::<SettingsStore, _>(|store, cx| {
        let mut user = store.raw_user_settings().cloned().unwrap_or_default();
        user.content.status_bar.get_or_insert_default().show = Some(show);
        match serde_json::to_string(&user) {
            Ok(json) => {
                if let Some(error) = store.set_user_settings(&json, cx).parse_error() {
                    log::error!("Post-It: {error}");
                }
            }
            Err(error) => log::error!("Post-It: {error}"),
        }
    });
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

    use super::super::file::tests::{
        active_editor, funnel, run, strings, tabs, views, window_with_files,
    };
    use language::Point;

    /// Summary counts the bytes Scintilla would hold: "héllo world\r\nfoo-bar\rbaz" read through
    /// M1 is 25 bytes in 3 lines, 21 characters without line endings and 5 words, with the file's
    /// path and times first (`NppCommands.cpp:2831-2906`). The command shows it in an alert.
    #[gpui::test]
    async fn summary_counts_the_documents_real_bytes(cx: &mut TestAppContext) {
        let (_folder, path, window, _) =
            crate::tests::one_document("s.txt", "héllo world\r\nfoo-bar\rbaz".as_bytes(), cx).await;
        let editor = window
            .read_with(cx, |multi, cx| {
                multi.workspace().read(cx).active_item_as::<Editor>(cx)
            })
            .expect("window")
            .expect("an editor");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.select_all(&editor::actions::SelectAll, window, cx)
        });
        let text = cx
            .update(|_, cx| super::summary_text(&editor, |n| n.to_string(), cx))
            .expect("a summary");
        let head = format!("Full file path: {}\nCreated: ", path.display());
        assert!(text.starts_with(&head), "{text}");
        assert!(
            text.ends_with(
                "Characters (without line endings): 21\nWords: 5\nLines: 3\n\
                 Document length: 25\n21 selected characters (25 bytes) in 1 ranges"
            ),
            "{text}"
        );
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        workspace.update_in(cx, |workspace, window, cx| {
            crate::commands::run("IDM_VIEW_SUMMARY", workspace, window, cx)
                .expect("performed")
                .detach()
        });
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "the Summary alert is shown");
    }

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

    /// What Post-It changes in a window: (Post-It, status bar shown, tab bar shown, on top).
    fn chrome(
        cx: &mut TestAppContext,
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &gpui::Entity<workspace::Workspace>,
    ) -> (bool, bool, bool, bool) {
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| {
                let id = window.window_handle().window_id();
                (
                    super::post_it(id, cx),
                    workspace.read(cx).status_bar_visible(cx),
                    super::shows_tab_bar(window, cx),
                    super::always_on_top(id, cx),
                )
            })
            .expect("window")
    }

    /// Post-It (Notepad_plus.cpp:6298-6409) hides the status bar and tab bar and keeps the window
    /// on top, then gives back what was there; Always on Top stays on when it was on before.
    #[gpui::test]
    async fn post_it_hides_the_chrome_and_gives_it_back(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[]).await;
        assert_eq!(chrome(cx, window, &workspace), (false, true, true, false));
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");
        assert_eq!(chrome(cx, window, &workspace), (true, false, false, true));
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");
        assert_eq!(chrome(cx, window, &workspace), (false, true, true, false));

        run(cx, window, &workspace, "IDM_VIEW_ALWAYSONTOP");
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");
        assert_eq!(chrome(cx, window, &workspace), (false, true, true, true));
    }

    /// Zed's status bar is one setting for the app, hidden while any window is in Post-It; a
    /// Post-It window that closes no longer counts, so the other windows get it back.
    #[gpui::test]
    async fn closing_a_post_it_window_gives_the_others_their_status_bar(cx: &mut TestAppContext) {
        let (first, first_workspace) = window_with_files(cx, &[]).await;
        let (second, second_workspace) = window_with_files(cx, &[]).await;
        run(cx, first, &first_workspace, "IDM_VIEW_POSTIT");
        assert_eq!(
            chrome(cx, second, &second_workspace),
            (false, false, true, false)
        );
        first
            .update(cx, |_, window, _| window.remove_window())
            .expect("window");
        cx.run_until_parked();
        assert_eq!(
            chrome(cx, second, &second_workspace),
            (false, true, true, false)
        );
        let forgotten = cx.read(|cx| {
            cx.try_global::<super::SpecialViews>()
                .is_none_or(|views| views.0.is_empty())
                && !cx
                    .try_global::<super::AlwaysOnTop>()
                    .is_some_and(|on_top| !on_top.0.is_empty())
        });
        assert!(forgotten);
    }

    /// Distraction Free's view of a window: (full screen, Post-It, active pane zoomed, centered).
    fn distraction(
        cx: &mut TestAppContext,
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &gpui::Entity<workspace::Workspace>,
    ) -> (bool, bool, bool, bool) {
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| {
                let workspace = workspace.read(cx);
                (
                    window.is_fullscreen(),
                    super::post_it(window.window_handle().window_id(), cx),
                    workspace.active_pane().read(cx).is_zoomed(),
                    workspace.centered_layout,
                )
            })
            .expect("window")
    }

    /// Distraction Free (`distractionFreeToggle`, Notepad_plus.cpp:6412-6484) is full screen plus
    /// Post-It plus the active view alone with padding; while it is on, Full Screen and Post-It do
    /// nothing (NppCommands.cpp:2477-2489), and it starts only from neither (2491-2496).
    #[gpui::test]
    async fn distraction_free_combines_full_screen_and_post_it(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        run(cx, window, &workspace, "IDM_VIEW_DISTRACTIONFREE");
        assert_eq!(
            distraction(cx, window, &workspace),
            (true, true, true, true)
        );
        run(cx, window, &workspace, "IDM_VIEW_FULLSCREENTOGGLE");
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");
        assert_eq!(
            distraction(cx, window, &workspace),
            (true, true, true, true)
        );
        run(cx, window, &workspace, "IDM_VIEW_DISTRACTIONFREE");
        assert_eq!(
            distraction(cx, window, &workspace),
            (false, false, false, false)
        );

        // Not from Post-It alone.
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");
        run(cx, window, &workspace, "IDM_VIEW_DISTRACTIONFREE");
        assert_eq!(
            distraction(cx, window, &workspace),
            (false, true, false, false)
        );
        run(cx, window, &workspace, "IDM_VIEW_POSTIT");

        // Left full screen by the window's green button: the command still leaves the rest.
        run(cx, window, &workspace, "IDM_VIEW_DISTRACTIONFREE");
        window
            .update(cx, |_, window, _| window.toggle_fullscreen())
            .expect("window");
        run(cx, window, &workspace, "IDM_VIEW_DISTRACTIONFREE");
        assert_eq!(
            distraction(cx, window, &workspace),
            (false, false, false, false)
        );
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

    fn view_field(attr: &str, cx: &mut TestAppContext) -> String {
        cx.update(|cx| crate::preferences::view_field(attr, cx))
    }

    /// The View menu's symbol toggles are kept in `config.xml`'s `ScintillaPrimaryView` for the
    /// exit write (`writeScintillaParams`, `Parameters.cpp:7585-7608`; `NppCommands.cpp:2568`,
    /// `:2587`, `:2606`, `:2628`, `:2709`, `:2747`), and Show Indent Guide turns Zed's guides
    /// off and on.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn view_toggles_are_kept_in_config(cx: &mut TestAppContext) {
        let _lock = crate::commands::representations_exclusive();
        let (window, workspace) = window_with_files(cx, &[]).await;
        let guides = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                AllLanguageSettings::get_global(cx)
                    .defaults
                    .indent_guides
                    .enabled
            })
        };
        assert!(guides(cx), "indentGuideLine starts `show`");
        for (command, attr, before, after) in [
            ("IDM_VIEW_TAB_SPACE", "whiteSpaceShow", "hide", "show"),
            ("IDM_VIEW_EOL", "eolShow", "hide", "show"),
            ("IDM_VIEW_NPC", "npcShow", "hide", "show"),
            ("IDM_VIEW_NPC_CCUNIEOL", "ccShow", "yes", "no"),
            ("IDM_VIEW_WRAP_SYMBOL", "wrapSymbolShow", "hide", "show"),
            ("IDM_VIEW_INDENT_GUIDE", "indentGuideLine", "show", "hide"),
        ] {
            assert_eq!(view_field(attr, cx), before, "{command}");
            run(cx, window, &workspace, command);
            assert_eq!(view_field(attr, cx), after, "{command}");
        }
        assert!(!guides(cx), "Show Indent Guide hides Zed's guides");
        run(cx, window, &workspace, "IDM_VIEW_INDENT_GUIDE");
        assert!(guides(cx));
    }

    /// `feedScintillaParam` (`Parameters.cpp:7288`, `:7310-7333`): the states `config.xml` holds
    /// are the View menu's at launch.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn config_view_state_applies(cx: &mut TestAppContext) {
        let _lock = crate::commands::representations_exclusive();
        let (window, workspace) = window_with_files(cx, &[]).await;
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            for (attr, raw) in [
                ("whiteSpaceShow", "show"),
                ("eolShow", "show"),
                ("npcShow", "show"),
                ("ccShow", "no"),
                ("wrapSymbolShow", "show"),
            ] {
                assert!(preferences.change("ScintillaPrimaryView", Some(attr), raw));
            }
            crate::preferences::apply(cx);
            assert_eq!(
                AllLanguageSettings::get_global(cx)
                    .defaults
                    .show_whitespaces,
                ShowWhitespaceSetting::All
            );
            assert!(crate::commands::end_of_line_shown(cx));
            assert!(crate::commands::npc_shown());
            assert!(!crate::commands::cc_uni_eol_shown());
            assert!(crate::commands::wrap_symbol_shown());
        });
        run(cx, window, &workspace, "IDM_VIEW_ALL_CHARACTERS");
        assert_eq!(
            view_field("ccShow", cx),
            "yes",
            "All Characters shows every symbol"
        );
    }

    /// `zoom` (`Parameters.cpp:7305`): the buffer font grows by that many points at launch
    /// (`Notepad_plus.cpp:411-413`); at exit the zoom is written back in whole points to `zoom`
    /// and `zoom2` (`:5934-5935`).
    #[gpui::test]
    async fn zoom_is_read_and_written(cx: &mut TestAppContext) {
        let (_window, _workspace) = window_with_files(cx, &[]).await;
        cx.update(|cx| {
            let size = |cx: &gpui::App| {
                f32::from(theme_settings::ThemeSettings::get_global(cx).buffer_font_size(cx))
            };
            let base = size(cx);
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("ScintillaPrimaryView", Some("zoom"), "3"));
            crate::preferences::apply_zoom(cx);
            assert_eq!(size(cx), base + 4., "3 points are 4 pixels");
            theme_settings::increase_buffer_font_size(cx);
            crate::preferences::record_zoom(cx);
            let config = &cx.global::<crate::preferences::Preferences>().config;
            assert_eq!(
                config.value("ScintillaPrimaryView", Some("zoom")),
                Some("4")
            );
            assert_eq!(
                config.value("ScintillaPrimaryView", Some("zoom2")),
                Some("4")
            );
        });
    }

    /// `paddingLeft` and `paddingRight` (`SCI_SETMARGINLEFT`/`RIGHT`, `Notepad_plus.cpp:444-448`)
    /// narrow the text: a long wrapped line takes more rows with either.
    #[gpui::test]
    async fn padding_narrows_the_text(cx: &mut TestAppContext) {
        // The 30-pixel margin must cross a word boundary at the default font size.
        let long = "x ".repeat(5000);
        let (_folder, _path, window, _) =
            crate::tests::one_document("pad.txt", long.as_bytes(), cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let editor = active_editor(cx, &workspace);
        editor.update(cx, |editor, cx| {
            editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
        });
        let rows = |cx: &mut TestAppContext| {
            for _ in 0..2 {
                window
                    .update(cx, |_, window, _| window.refresh())
                    .expect("window");
                cx.run_until_parked();
                gpui::VisualTestContext::from_window(window.into(), cx)
                    .update(|window, cx| window.draw(cx).clear(cx));
            }
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.snapshot(window, cx).max_point().row().0
                    })
                })
                .expect("window")
        };
        let pad = |attr: &str, raw: &str, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                assert!(preferences.change("ScintillaPrimaryView", Some(attr), raw));
                crate::preferences::apply(cx);
            });
        };
        let plain = rows(cx);
        assert!(plain > 0, "the line wraps");
        pad("paddingLeft", "30", cx);
        let left = rows(cx);
        assert!(
            left > plain,
            "{left} rows with a left padding, {plain} without"
        );
        pad("paddingLeft", "0", cx);
        pad("paddingRight", "30", cx);
        let right = rows(cx);
        assert!(
            right > plain,
            "{right} rows with a right padding, {plain} without"
        );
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

    /// VIEW-HIDE-1: next to hidden lines, Delete and Backspace remove one character, as Scintilla
    /// does (Editor.cxx:2418). Zed deletes a fold as a unit (`Z/editor/src/editor.rs:5325`), so a
    /// hidden section folds the lines' text alone and leaves the breaks around it outside.
    #[gpui::test]
    async fn an_edit_beside_hidden_lines_removes_one_character(cx: &mut TestAppContext) {
        for (at, backspace, expected) in [
            (Point::new(0, 1), false, "asecret\nz"),
            (Point::new(2, 0), true, "a\nsecretz"),
        ] {
            let (window, workspace) = window_with_files(cx, &[("h.txt", "a\nsecret\nz")]).await;
            let editor = active_editor(cx, &workspace);
            let select = |range: std::ops::Range<Point>, cx: &mut TestAppContext| {
                window
                    .update(cx, |_, window, cx| {
                        editor.update(cx, |editor, cx| {
                            editor.change_selections(Default::default(), window, cx, |s| {
                                s.select_ranges([range])
                            })
                        })
                    })
                    .expect("window");
            };
            select(Point::new(1, 0)..Point::new(1, 6), cx);
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        crate::commands::run("IDM_VIEW_HIDELINES", workspace, window, cx)
                    })
                })
                .expect("window");
            select(at..at, cx);
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        if backspace {
                            editor.backspace(&Default::default(), window, cx);
                        } else {
                            editor.delete(&Default::default(), window, cx);
                        }
                    })
                })
                .expect("window");
            let text = editor.read_with(cx, |editor, cx| editor.text(cx));
            assert_eq!(text, expected, "backspace: {backspace}");
        }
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

    /// Move to Other View sends the document to `otherView()` (`Notepad_plus.cpp:5196`,
    /// VIEW-MOVE-1): from the main view to the sub view, which it creates, and from the sub view
    /// back to the main view, never to a third pane. A moved view's last tab hides the view.
    #[gpui::test]
    async fn move_goes_to_the_other_view_from_either_view(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b")]).await;
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["a.txt"], &["b.txt"]]), 1)
        );
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(views(cx, &workspace), (strings(&[&["a.txt", "b.txt"]]), 0));
        funnel(cx, window, &workspace, "IDM_VIEW_TAB_PREV");
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["b.txt"], &["a.txt"]]), 1)
        );
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(views(cx, &workspace), (strings(&[&["b.txt", "a.txt"]]), 0));
    }

    /// A pinned document moved or cloned to the other view arrives pinned, as that view's last
    /// pinned tab (`docGotoAnotherEditView`, `Notepad_plus.cpp:5244-5249`, `tabToStart` stopping at
    /// the pinned tabs, `TabBar.cpp:486-502`, `:1892`).
    #[gpui::test]
    async fn a_pinned_document_arrives_pinned_in_the_other_view(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        funnel(cx, window, &workspace, "IDM_VIEW_SWITCHTO_OTHER_VIEW");
        let pinned = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .panes()
                    .iter()
                    .map(|pane| pane.read(cx).pinned_count())
                    .collect::<Vec<_>>()
            })
        };
        let main = workspace.read_with(cx, |workspace, _| workspace.panes()[0].clone());
        main.update(cx, |pane, _| pane.set_pinned_count(2));
        funnel(cx, window, &workspace, "IDM_VIEW_TAB_START");
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["b.txt"], &["a.txt", "c.txt"]]), 1)
        );
        assert_eq!(
            pinned(cx),
            [1, 1],
            "a.txt stays pinned, b.txt keeps its pin"
        );
        funnel(cx, window, &workspace, "IDM_VIEW_SWITCHTO_OTHER_VIEW");
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["b.txt"], &["a.txt", "b.txt", "c.txt"]]), 1)
        );
        assert_eq!(
            pinned(cx),
            [1, 2],
            "the clone of a pinned document is pinned"
        );
    }

    /// The same when the other view is hidden: the view Move or Clone makes shows the pinned
    /// document pinned (`Notepad_plus.cpp:5222-5226`, then `:5244-5249`; Codex review 5).
    #[gpui::test]
    async fn a_pinned_document_arrives_pinned_in_a_new_view(cx: &mut TestAppContext) {
        for (command, kept) in [
            ("IDM_VIEW_GOTO_ANOTHER_VIEW", 2),
            ("IDM_VIEW_CLONE_TO_ANOTHER_VIEW", 3),
        ] {
            let (window, workspace) =
                window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
            let main = workspace.read_with(cx, |workspace, _| workspace.panes()[0].clone());
            main.update(cx, |pane, _| pane.set_pinned_count(3));
            funnel(cx, window, &workspace, command);
            let pinned = workspace.read_with(cx, |workspace, cx| {
                workspace
                    .panes()
                    .iter()
                    .map(|pane| pane.read(cx).pinned_count())
                    .collect::<Vec<_>>()
            });
            assert_eq!(views(cx, &workspace).0.len(), 2, "{command}");
            assert_eq!(pinned, [kept, 1], "{command}: c.txt arrives pinned");
        }
    }

    /// Two clones sent before the first has made the sub view run one after the other, as
    /// Notepad++ runs its commands: the second finds the sub view the first made, and there are
    /// never three views (Codex review 4).
    #[gpui::test]
    async fn two_queued_clones_make_one_sub_view(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b")]).await;
        let (_, _, id) = npp_core::menu::commands()
            .into_iter()
            .find(|(_, _, id)| id.name == "IDM_VIEW_CLONE_TO_ANOTHER_VIEW")
            .expect("a menu command");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::menus::run(workspace, id, window, cx);
                    crate::menus::run(workspace, id, window, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["a.txt", "b.txt"], &["b.txt"]]), 0)
        );
    }

    /// The sub view opens beside the main view, or below it when `ScintillaViewsSplitter` is
    /// `horizontal` (`Notepad_plus.cpp:500-504`).
    #[gpui::test]
    async fn the_sub_view_opens_where_the_splitter_says(cx: &mut TestAppContext) {
        for (splitter, below) in [("vertical", false), ("horizontal", true)] {
            let (window, workspace) =
                window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b")]).await;
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                assert!(preferences.change("ScintillaViewsSplitter", None, splitter));
            });
            funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
            let vcx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
            vcx.run_until_parked();
            let (main, sub) = workspace.update(vcx, |workspace, _| {
                let panes = workspace.panes();
                (
                    workspace
                        .bounding_box_for_pane(&panes[0])
                        .expect("laid out"),
                    workspace
                        .bounding_box_for_pane(&panes[1])
                        .expect("laid out"),
                )
            });
            assert_eq!(
                sub.top() > main.top(),
                below,
                "{splitter}: {main:?} {sub:?}"
            );
            assert_eq!(
                sub.left() > main.left(),
                !below,
                "{splitter}: {main:?} {sub:?}"
            );
        }
    }

    /// Moving a view's only tab while the other view is hidden does nothing
    /// (`Notepad_plus.cpp:5182-5189`).
    #[gpui::test]
    async fn moving_the_only_tab_to_a_hidden_view_does_nothing(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(views(cx, &workspace), (strings(&[&["a.txt"]]), 0));
    }

    /// Clone to Other View adds the document to the other view from either view; where the other
    /// view already shows it, that tab is activated instead (`Notepad_plus.cpp:5197-5201`), and a
    /// Move from there closes the source tab only.
    #[gpui::test]
    async fn clone_goes_to_the_other_view_from_either_view(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b")]).await;
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        let two = strings(&[&["a.txt", "b.txt"], &["b.txt"]]);
        assert_eq!(views(cx, &workspace), (two.clone(), 1));
        // From the sub view: the main view already shows b.txt, so it is activated there.
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        assert_eq!(views(cx, &workspace), (two.clone(), 0));
        let active = active_editor(cx, &workspace);
        let title = active.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).title(cx).to_string()
        });
        assert_eq!(title, "b.txt");
        // a.txt from the main view, then back from the sub view.
        funnel(cx, window, &workspace, "IDM_VIEW_TAB_PREV");
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        let three = strings(&[&["a.txt", "b.txt"], &["b.txt", "a.txt"]]);
        assert_eq!(views(cx, &workspace), (three.clone(), 1));
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        assert_eq!(views(cx, &workspace), (three, 0));
        // Move from the main view, where the sub view shows a.txt too: only the source closes.
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["b.txt"], &["b.txt", "a.txt"]]), 1)
        );
    }
}
