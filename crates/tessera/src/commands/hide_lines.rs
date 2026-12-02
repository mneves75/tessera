//! View › Hide Lines (docs/spec/12-macos-integration.md, VIEW-HIDE-1): the selected lines become
//! a hidden section, Zed's fold over the lines' text alone with a placeholder of Tessera's that
//! reveals them when clicked. The line break before and after a section stays outside the fold,
//! so Delete or Backspace beside it removes one character, as Scintilla's hidden lines do
//! (`Editor.cxx:2418`); Zed's Unfold All and fold toggles leave a section hidden, as Notepad++'s
//! Unfold All hides marked lines again (`ScintillaEditView.cpp:2702`).

use std::any::TypeId;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use editor::display_map::{Crease, FoldPlaceholder};
use editor::{Anchor, Editor, ToPoint as _};
use gpui::{
    App, Context, Entity, EntityId, Global, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};
use language::{Bias, Point};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them). Hiding changes view state, so plugins may not
/// run it (`plugins::PLUGIN_COMMANDS`).
pub(crate) const STAYS_IN: &[&str] = &["IDM_VIEW_HIDELINES"];

pub(crate) const REACHES_OUT: &[&str] = &[];

/// The type tag of a hidden section's fold, so merging or revealing removes only these.
struct HiddenLines;

/// A hidden section's fold: from the first hidden line's start to the last one's end, or, for one
/// empty line, which has no text to fold, the line break before it (`behind`).
#[derive(Clone)]
struct Section {
    range: Range<Anchor>,
    behind: bool,
}

/// Each editor's hidden sections.
#[derive(Default)]
struct Sections(HashMap<EntityId, Vec<Section>>);

impl Global for Sections {}

/// `NppCommands.cpp:2758-2762`: the active view hides its selected lines.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if name == "IDM_VIEW_HIDELINES"
        && let Some(editor) = workspace.active_item_as::<Editor>(cx)
    {
        hide(&editor, cx);
    }
    super::done()
}

/// `ScintillaEditView::hideLines` (`ScintillaEditView.cpp:4126-4209`): the lines from the
/// selection's start to its end, never the first or the last line of the document (nothing in a
/// document of fewer than three lines); a section touching or overlapping another one becomes one
/// with it, as Notepad++ merges a section whose markers meet another's (4170-4202). Empty lines
/// hide as any others; one empty line alone folds the line break before it.
fn hide(editor: &Entity<Editor>, cx: &mut App) {
    let id = editor.entity_id();
    if !cx.default_global::<Sections>().0.contains_key(&id) {
        cx.global_mut::<Sections>().0.insert(id, Vec::new());
        cx.observe(editor, |editor, cx| rehide(&editor, cx))
            .detach();
        cx.observe_release(editor, move |_, cx| {
            if cx.has_global::<Sections>() {
                cx.global_mut::<Sections>().0.remove(&id);
            }
        })
        .detach();
    }
    let sections = cx.global::<Sections>().0[&id].clone();
    let weak = editor.downgrade();
    editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let buffer = display.buffer_snapshot();
        let selection = editor.selections.newest::<Point>(&display);
        let lines = buffer.max_point().row + 1;
        if lines < 3 {
            return;
        }
        let (mut start, mut end) = (selection.start.row.max(1), selection.end.row.min(lines - 2));
        if start > end {
            return;
        }
        let rows = |section: &Section| {
            let (first, last) = (
                section.range.start.to_point(buffer).row,
                section.range.end.to_point(buffer).row,
            );
            (if section.behind { last } else { first }, last)
        };
        let (mut kept, mut merged) = (sections, Vec::new());
        let mut changed = true;
        while changed {
            changed = false;
            kept.retain(|section| {
                let (first, last) = rows(section);
                let touches = first <= end + 1 && last + 1 >= start;
                if touches {
                    (start, end) = (start.min(first), end.max(last));
                    merged.push(section.range.clone());
                    changed = true;
                }
                !touches
            });
        }
        let mut from = Point::new(start, 0);
        let to = buffer.clip_point(Point::new(end, u32::MAX), Bias::Left);
        let behind = from == to;
        if behind {
            from = buffer.clip_point(Point::new(start - 1, u32::MAX), Bias::Left);
        }
        let range = buffer.anchor_after(from)..buffer.anchor_before(to);
        let tag = TypeId::of::<HiddenLines>();
        editor.display_map.update(cx, |map, cx| {
            map.remove_folds_with_type(merged, tag, cx);
            map.fold(vec![Crease::simple(range.clone(), placeholder(weak))], cx);
        });
        kept.push(Section { range, behind });
        cx.global_mut::<Sections>().0.insert(id, kept);
        cx.notify();
    });
}

/// Folds again each section something else opened (Unfold All, a fold toggle) and forgets one
/// whose text is gone.
fn rehide(editor: &Entity<Editor>, cx: &mut App) {
    let id = editor.entity_id();
    let Some(sections) = cx
        .try_global::<Sections>()
        .and_then(|sections| sections.0.get(&id))
        .filter(|sections| !sections.is_empty())
        .cloned()
    else {
        return;
    };
    let weak = editor.downgrade();
    editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let buffer = display.buffer_snapshot();
        let tag = Some(TypeId::of::<HiddenLines>());
        let live: Vec<_> = sections
            .into_iter()
            .filter(|section| section.range.start.cmp(&section.range.end, buffer).is_lt())
            .collect();
        let open: Vec<_> = live
            .iter()
            .map(|section| &section.range)
            .filter(|range| {
                !display
                    .folds_in_range(range.start..range.end)
                    .any(|fold| fold.placeholder.type_tag == tag)
            })
            .map(|range| Crease::simple(range.clone(), placeholder(weak.clone())))
            .collect();
        cx.global_mut::<Sections>().0.insert(id, live);
        if !open.is_empty() {
            editor.display_map.update(cx, |map, cx| map.fold(open, cx));
            cx.notify();
        }
    });
}

/// Shows the sections within `range` again, as a click on Notepad++'s margin arrow does
/// (`hidelineMarkerClicked`, `ScintillaEditView.cpp:4211`).
fn reveal(editor: &Entity<Editor>, range: Range<Anchor>, cx: &mut App) {
    let id = editor.entity_id();
    editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let buffer = display.buffer_snapshot();
        if let Some(sections) = cx.global_mut::<Sections>().0.get_mut(&id) {
            sections.retain(|section| {
                section.range.end.cmp(&range.start, buffer).is_lt()
                    || section.range.start.cmp(&range.end, buffer).is_gt()
            });
        }
        let tag = TypeId::of::<HiddenLines>();
        editor
            .display_map
            .update(cx, |map, cx| map.remove_folds_with_type([range], tag, cx));
        cx.notify();
    });
}

/// Zed's fold placeholder, tagged as a hidden section, whose click reveals it.
fn placeholder(editor: WeakEntity<Editor>) -> FoldPlaceholder {
    FoldPlaceholder {
        render: Arc::new(move |fold_id, range, cx| {
            let editor = editor.clone();
            FoldPlaceholder::fold_element(fold_id, cx)
                .cursor_pointer()
                .child("⋯")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    if let Some(editor) = editor.upgrade() {
                        reveal(&editor, range.clone(), cx);
                    }
                    cx.stop_propagation();
                })
                .into_any_element()
        }),
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<HiddenLines>()),
        ..FoldPlaceholder::default()
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::super::file::tests::{active_editor, run, window_with_files};
    use super::*;

    /// VIEW-HIDE-1 (ScintillaEditView.cpp:4126-4209, :2702, :4211): the selected lines are hidden
    /// behind one placeholder; the first and last lines never are; a section touching another
    /// merges with it; Unfold All leaves it hidden; an edit inside it or on the line before it
    /// keeps it hidden; revealing shows every line again. A view command: `tessera-cli run`
    /// performs it, plugins may not.
    #[gpui::test]
    async fn hidden_lines_stay_hidden_until_revealed(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("h.txt", "a\nb\nc\nd\ne\nf")]).await;
        let editor = active_editor(cx, &workspace);
        let select = |rows: Range<u32>, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([Point::new(rows.start, 0)..Point::new(rows.end, 0)])
                        })
                    })
                })
                .expect("window");
        };
        let shown = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            editor.update(cx, |editor, cx| editor.display_text(cx))
        };
        let sections = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                cx.try_global::<Sections>()
                    .and_then(|sections| sections.0.get(&editor.entity_id()))
                    .map_or(0, Vec::len)
            })
        };

        // The first line alone cannot be hidden; with the second, only the second is.
        select(0..0, cx);
        run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        assert_eq!(shown(cx), "a\nb\nc\nd\ne\nf");
        select(0..1, cx);
        run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        assert_eq!(shown(cx), "a\n⋯\nc\nd\ne\nf");
        // The next line touches that section: one section of two lines.
        select(2..2, cx);
        run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        assert_eq!(shown(cx), "a\n⋯\nd\ne\nf");
        assert_eq!(sections(cx), 1);
        // The last line is never hidden.
        select(4..5, cx);
        run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        assert_eq!(shown(cx), "a\n⋯\nd\n⋯\nf");
        assert_eq!(sections(cx), 2);

        // Unfold All, as Zed performs it for the menu, hides them again.
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.unfold_all(&editor::actions::UnfoldAll, window, cx)
                })
            })
            .expect("window");
        assert_eq!(shown(cx), "a\n⋯\nd\n⋯\nf");

        // An edit inside a section and one on the line before it keep it hidden.
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        buffer.update(cx, |buffer, cx| buffer.edit([(4..5, "see")], None, cx));
        buffer.update(cx, |buffer, cx| buffer.edit([(0..1, "aa")], None, cx));
        assert_eq!(shown(cx), "aa\n⋯\nd\n⋯\nf");
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "aa\nb\nsee\nd\ne\nf"
        );

        // A click on the first placeholder reveals that section only.
        let first = editor.read_with(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            snapshot.anchor_after(Point::new(1, 0))..snapshot.anchor_before(Point::new(2, 3))
        });
        cx.update(|cx| reveal(&editor, first, cx));
        assert_eq!(shown(cx), "aa\nb\nsee\nd\n⋯\nf");
        assert_eq!(sections(cx), 1);

        assert_eq!(
            crate::commands::reach("IDM_VIEW_HIDELINES"),
            Some(crate::menus::Reach::Editor)
        );
        assert!(!crate::plugins::PLUGIN_COMMANDS.contains(&"IDM_VIEW_HIDELINES"));
    }

    /// VIEW-HIDE-1 (ScintillaEditView.cpp:4126-4209): Notepad++ hides empty lines as it hides any
    /// others. Two empty lines fold behind one placeholder; one empty line folds the break before
    /// it, so the placeholder ends the line above; Unfold All leaves both hidden, a section
    /// between them merges all three, and revealing shows every line again.
    #[gpui::test]
    async fn a_section_of_empty_lines_is_hidden(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("e.txt", "a\n\n\nd\n\nf")]).await;
        let editor = active_editor(cx, &workspace);
        let hide = |rows: Range<u32>, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([Point::new(rows.start, 0)..Point::new(rows.end, 0)])
                        })
                    })
                })
                .expect("window");
            run(cx, window, &workspace, "IDM_VIEW_HIDELINES");
        };
        let shown = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            editor.update(cx, |editor, cx| editor.display_text(cx))
        };
        let sections = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                cx.try_global::<Sections>()
                    .and_then(|sections| sections.0.get(&editor.entity_id()))
                    .map_or(0, Vec::len)
            })
        };

        hide(1..2, cx);
        assert_eq!(shown(cx), "a\n⋯\nd\n\nf");
        hide(4..4, cx);
        assert_eq!(shown(cx), "a\n⋯\nd⋯\nf");
        assert_eq!(sections(cx), 2);

        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.unfold_all(&editor::actions::UnfoldAll, window, cx)
                })
            })
            .expect("window");
        assert_eq!(shown(cx), "a\n⋯\nd⋯\nf");

        // Line 3 touches both sections: one section from line 1 to line 4.
        hide(3..3, cx);
        assert_eq!(shown(cx), "a\n⋯\nf");
        assert_eq!(sections(cx), 1);

        let all = editor.read_with(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            snapshot.anchor_after(Point::new(1, 0))..snapshot.anchor_before(Point::new(4, 0))
        });
        cx.update(|cx| reveal(&editor, all, cx));
        assert_eq!(shown(cx), "a\n\n\nd\n\nf");
        assert_eq!(sections(cx), 0);
    }
}
