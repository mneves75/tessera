//! Search › Change History (`IDM_SEARCH_CHANGED_NEXT`, `IDM_SEARCH_CHANGED_PREV`,
//! `IDM_SEARCH_CLEAR_CHANGE_HISTORY`, `NppCommands.cpp:1980-1988`; docs/spec/04-search.md,
//! SRCH-CHG-1). Scintilla marks every line changed since the document was opened, saved or not
//! (`SC_MARKNUM_HISTORY_*`). Zed keeps no such markers, so Tessera reads them from the buffer's
//! own edits since its origin: the text it was opened with, or the text when Clear Change History
//! last ran (`edits_since`).

use std::collections::HashMap;

use editor::Editor;
use gpui::{Entity, EntityId, Global, Window};
use language::Buffer;
use text::{BufferSnapshot, Point};
use workspace::Workspace;

type Context<'a> = gpui::Context<'a, Workspace>;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_SEARCH_CHANGED_NEXT",
    "IDM_SEARCH_CHANGED_PREV",
    "IDM_SEARCH_CLEAR_CHANGE_HISTORY",
];

/// The commands here whose handler reaches past the editor (ADR 0021; `tessera-cli run` refuses
/// them).
pub(crate) const REACHES_OUT: &[&str] = &[];

/// The text each document's history starts from: as opened ([`init`]), or as Clear Change
/// History left it.
#[derive(Default)]
struct Origins(HashMap<EntityId, BufferSnapshot>);

impl Global for Origins {}

/// Each document's origin is its text when an editor first shows it, once it is loaded and
/// decoded (Zed builds a buffer before its text arrives, so its first version is not the text
/// opened).
pub(crate) fn init(cx: &mut gpui::App) {
    cx.observe_new(|editor: &mut Editor, _, cx: &mut gpui::Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let snapshot = buffer.read(cx).text_snapshot();
        cx.default_global::<Origins>()
            .0
            .entry(buffer.entity_id())
            .or_insert(snapshot);
    })
    .detach();
}

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return super::done();
    };
    if name == "IDM_SEARCH_CLEAR_CHANGE_HISTORY" {
        // Notepad_plus.cpp:9349-9376. Scintilla also empties the undo buffer; Zed keeps its
        // undo history (SRCH-CHG-1, deviation).
        let snapshot = buffer.read(cx).text_snapshot();
        cx.default_global::<Origins>()
            .0
            .insert(buffer.entity_id(), snapshot);
        return super::done();
    }
    let marked = changed_lines(&buffer, cx);
    let current = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        editor.selections.newest::<Point>(&display).head().row as usize
    });
    let found = if name == "IDM_SEARCH_CHANGED_NEXT" {
        npp_core::change_history::next(&marked, current)
    } else {
        npp_core::change_history::previous(&marked, current)
    };
    // No change: Notepad++ beeps (`:9447-9452`); Tessera does nothing.
    if let Some(line) = found {
        let point = Point::new(u32::try_from(line).unwrap_or(u32::MAX), 0);
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([point..point])
            })
        });
    }
    super::done()
}

/// Per line of `buffer`, whether it changed since its origin: every line an edit since then
/// touches, a deletion marking the line it left.
fn changed_lines(buffer: &Entity<Buffer>, cx: &gpui::App) -> Vec<bool> {
    let snapshot = buffer.read(cx).text_snapshot();
    let mut marked = vec![false; snapshot.max_point().row as usize + 1];
    let origin = cx
        .try_global::<Origins>()
        .and_then(|origins| origins.0.get(&buffer.entity_id()));
    let Some(origin) = origin else {
        return marked;
    };
    for edit in snapshot.edits_since::<Point>(origin.version()) {
        let (first, last) = (edit.new.start.row as usize, edit.new.end.row as usize);
        for line in marked.iter_mut().take(last + 1).skip(first) {
            *line = true;
        }
    }
    marked
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use text::Point;
    use workspace::{MultiWorkspace, Workspace};

    use super::super::file::tests::{active_editor, run, window_with_files};

    fn caret(cx: &mut TestAppContext, editor: &Entity<Editor>) -> u32 {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            editor.selections.newest::<Point>(&display).head().row
        })
    }

    fn edit_line(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        row: u32,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let at = Point::new(row, 0);
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([at..at])
                    });
                    editor.insert("*", window, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn go(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        editor: &Entity<Editor>,
        name: &str,
    ) -> u32 {
        run(cx, window, workspace, name);
        caret(cx, editor)
    }

    /// Notepad_plus.cpp:9379-9454: Next and Previous visit the changed lines block by block,
    /// wrapping; Clear Change History (`:9349-9376`) leaves none to visit.
    #[gpui::test]
    async fn change_history_visits_changed_lines(cx: &mut TestAppContext) {
        let text = "l0\nl1\nl2\nl3\nl4\nl5\nl6";
        let (window, workspace) = window_with_files(cx, &[("a.txt", text)]).await;
        let editor = active_editor(cx, &workspace);
        for row in [1, 2, 5] {
            edit_line(cx, window, &editor, row);
        }
        let next = "IDM_SEARCH_CHANGED_NEXT";
        let previous = "IDM_SEARCH_CHANGED_PREV";
        // The caret is on line 5 after the last edit.
        assert_eq!(go(cx, window, &workspace, &editor, next), 1, "wraps");
        assert_eq!(
            go(cx, window, &workspace, &editor, next),
            5,
            "skips the rest of the block"
        );
        assert_eq!(go(cx, window, &workspace, &editor, previous), 2);
        assert_eq!(
            go(cx, window, &workspace, &editor, previous),
            5,
            "wraps back"
        );
        run(cx, window, &workspace, "IDM_SEARCH_CLEAR_CHANGE_HISTORY");
        assert_eq!(
            go(cx, window, &workspace, &editor, next),
            5,
            "nothing to visit"
        );
        edit_line(cx, window, &editor, 3);
        assert_eq!(
            go(cx, window, &workspace, &editor, previous),
            3,
            "only the new change"
        );
        assert_eq!(go(cx, window, &workspace, &editor, next), 3);
    }
}
