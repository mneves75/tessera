//! Search › Change History (`IDM_SEARCH_CHANGED_NEXT`, `IDM_SEARCH_CHANGED_PREV`,
//! `IDM_SEARCH_CLEAR_CHANGE_HISTORY`, `NppCommands.cpp:1980-1988`; docs/spec/04-search.md,
//! SRCH-CHG-1). Scintilla marks every line changed since the document was opened, saved or not
//! (`SC_MARKNUM_HISTORY_*`). Zed keeps no such markers, so Tessera reads them from the buffer's
//! own edits since its origin: the text it was opened with, or the text when Clear Change History
//! last ran (`edits_since`).

use std::collections::HashMap;

use editor::Editor;
use gpui::{Entity, EntityId, Global, Window};
use language::{Buffer, BufferEvent};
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
        // The margin follows every edit, save and reload of the document, repainted once the
        // event's effects settle: painting inside the buffer's event leaves a reinterpreted
        // document read-only (`character_set_recovers_an_undecodable_file`).
        cx.subscribe(&buffer, |_, buffer, event: &BufferEvent, cx| {
            if matches!(
                event,
                BufferEvent::Edited { .. }
                    | BufferEvent::Saved
                    | BufferEvent::Reloaded
                    | BufferEvent::DirtyChanged
            ) {
                let editor = cx.entity().downgrade();
                cx.defer(move |cx| {
                    editor
                        .update(cx, |editor, cx| paint(editor, &buffer, cx))
                        .ok();
                });
            }
        })
        .detach();
        paint(editor, &buffer, cx);
    })
    .detach();
}

/// Change history was turned off this session: `NPPM_INTERNAL_ENABLECHANGEHISTORY` greys its
/// three items once both displays are off and never runs again until the next session
/// (`stopActionUntilNextSession`, `NppBigSwitch.cpp:3625`, `:3641-3658`), at startup
/// (`Notepad_plus_Window.cpp:343`) or from Preferences (`preferenceDlg.cpp:3240`, `:3272`).
struct Stopped;

impl Global for Stopped {}

/// Whether change history is off for the session (CMD-STATE-1), latched the first time the menu
/// bar reads `isChangeHistoryEnabled` at 0: every `config.xml` change rebuilds the bar
/// (`preferences::apply`).
pub(crate) fn stopped(cx: &mut gpui::App) -> bool {
    if cx.has_global::<Stopped>() {
        return true;
    }
    let value = crate::preferences::view_field("isChangeHistoryEnabled", cx);
    let stops = npp_core::menu_state::change_history_stops(&value);
    if stops {
        cx.set_global(Stopped);
    }
    stops
}

/// "Change History modified" and "Change History saved" of stylers.model.xml:1994-1997, the
/// markers' colours.
pub(super) fn modified_colour(_cx: &gpui::App) -> gpui::Hsla {
    gpui::rgb(0xFF8000).into()
}

pub(super) fn saved_colour(_cx: &gpui::App) -> gpui::Hsla {
    gpui::rgb(0x00A000).into()
}

/// The two margin markers (`SC_MARKNUM_HISTORY_MODIFIED`, `SC_MARKNUM_HISTORY_SAVED`).
struct Modified;
struct Saved;

/// Draws the change-history margin on `editor` as Zed gutter highlights: a line changed since the
/// origin and since the last save is modified, one changed since the origin but saved since is
/// saved. `config.xml`'s `isChangeHistoryEnabled` (`Parameters.cpp:7151-7170`) shows the margin
/// at 1 and 3; 0 and 2 (indicator only) draw none.
fn paint(editor: &mut Editor, buffer: &Entity<Buffer>, cx: &mut gpui::Context<Editor>) {
    let shown = cx
        .try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| {
            preferences
                .config
                .value("ScintillaPrimaryView", Some("isChangeHistoryEnabled"))
        })
        .is_none_or(|value| matches!(value, "1" | "3"));
    if !shown {
        editor.clear_gutter_highlights::<Modified>(cx);
        editor.clear_gutter_highlights::<Saved>(cx);
        return;
    }
    let changed = changed_lines(buffer, cx);
    let read = buffer.read(cx);
    let snapshot = read.text_snapshot();
    let mut since_save = vec![false; changed.len()];
    for edit in snapshot.edits_since::<Point>(read.saved_version()) {
        let (first, last) = (edit.new.start.row as usize, edit.new.end.row as usize);
        for line in since_save.iter_mut().take(last + 1).skip(first) {
            *line = true;
        }
    }
    let rows = |modified: bool| -> Vec<std::ops::Range<u32>> {
        let mut ranges: Vec<std::ops::Range<u32>> = Vec::new();
        for (row, _) in changed
            .iter()
            .zip(&since_save)
            .enumerate()
            .filter(|(_, (changed, since))| **changed && **since == modified)
        {
            let row = row as u32;
            match ranges.last_mut() {
                Some(last) if last.end == row => last.end = row + 1,
                _ => ranges.push(row..row + 1),
            }
        }
        ranges
    };
    let (modified, saved) = (rows(true), rows(false));
    let multi = editor.buffer().read(cx).snapshot(cx);
    let anchors = |ranges: Vec<std::ops::Range<u32>>| -> Vec<std::ops::Range<editor::Anchor>> {
        ranges
            .into_iter()
            .map(|rows| {
                let last = rows.end - 1;
                multi.anchor_before(Point::new(rows.start, 0))
                    ..multi.anchor_after(Point::new(last, snapshot.line_len(last)))
            })
            .collect()
    };
    let (modified, saved) = (anchors(modified), anchors(saved));
    editor.highlight_gutter::<Modified>(modified, modified_colour, cx);
    editor.highlight_gutter::<Saved>(saved, saved_colour, cx);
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
        // Notepad_plus.cpp:9349-9376: `SCI_EMPTYUNDOBUFFER`, then the markers restart from the
        // text as it is; the caret stays.
        crate::documents::forget_history(&buffer, cx);
        let snapshot = buffer.read(cx).text_snapshot();
        cx.default_global::<Origins>()
            .0
            .insert(buffer.entity_id(), snapshot);
        let editors: Vec<Entity<Editor>> = workspace
            .items_of_type::<Editor>(cx)
            .filter(|editor| {
                editor.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(&buffer)
            })
            .collect();
        for editor in editors {
            editor.update(cx, |editor, cx| paint(editor, &buffer, cx));
        }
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

    /// The rows each colour of the change-history margin covers, as Zed paints them.
    fn margin(cx: &mut TestAppContext, editor: &Entity<Editor>) -> (Vec<u32>, Vec<u32>) {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let all = snapshot.anchor_before(editor::MultiBufferOffset(0))
                ..snapshot.anchor_after(snapshot.len());
            let (mut modified, mut saved) = (Vec::new(), Vec::new());
            for (range, colour) in editor.gutter_highlights_in_range(all, &display, cx) {
                let rows = range.start.row().0..=range.end.row().0;
                if colour == super::modified_colour(cx) {
                    modified.extend(rows);
                } else if colour == super::saved_colour(cx) {
                    saved.extend(rows);
                }
            }
            (modified, saved)
        })
    }

    /// The change-history margin (`SC_MARKNUM_HISTORY_MODIFIED` in "Change History modified"'s
    /// orange, `_SAVED` in "Change History saved"'s green; stylers.model.xml:1994-1997): an edited
    /// line is modified, and once saved it is saved until edited again.
    #[gpui::test]
    async fn change_history_margin_marks_modified_and_saved_lines(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "l0\nl1\nl2\nl3")]).await;
        let editor = active_editor(cx, &workspace);
        edit_line(cx, window, &editor, 0);
        assert_eq!(margin(cx, &editor), (vec![0], vec![]));
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        buffer.update(cx, |buffer, cx| {
            let version = buffer.version();
            buffer.did_save(version, None, cx);
        });
        cx.run_until_parked();
        assert_eq!(margin(cx, &editor), (vec![], vec![0]));
        edit_line(cx, window, &editor, 2);
        assert_eq!(margin(cx, &editor), (vec![2], vec![0]));
        run(cx, window, &workspace, "IDM_SEARCH_CLEAR_CHANGE_HISTORY");
        assert_eq!(margin(cx, &editor), (vec![], vec![]));
        // `isChangeHistoryEnabled="0"` draws no margin.
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "ScintillaPrimaryView",
                Some("isChangeHistoryEnabled"),
                "0",
            )
        });
        edit_line(cx, window, &editor, 3);
        assert_eq!(margin(cx, &editor), (vec![], vec![]));
    }

    /// `clearChangesHistory` (Notepad_plus.cpp:9369) sends `SCI_EMPTYUNDOBUFFER`: nothing is left
    /// to undo, and the text stays.
    #[gpui::test]
    async fn clear_change_history_empties_undo(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "l0\nl1")]).await;
        let editor = active_editor(cx, &workspace);
        edit_line(cx, window, &editor, 1);
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        assert!(buffer.read_with(cx, |buffer, _| buffer.peek_undo_stack().is_some()));
        run(cx, window, &workspace, "IDM_SEARCH_CLEAR_CHANGE_HISTORY");
        assert!(buffer.read_with(cx, |buffer, _| buffer.peek_undo_stack().is_none()));
        assert_eq!(buffer.read_with(cx, |buffer, _| buffer.text()), "l0\n*l1");
    }
}
