//! Tessera's handlers for the Search menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::collections::BTreeSet;
use std::ops::Range;

use editor::{Editor, MultiBufferOffset};
use gpui::{App, ClipboardItem, Context, Entity, TaskExt as _, Window};
use language::{Buffer, Point, ToOffset as _};
use project::Project;
use search::{BufferSearchBar, SearchOptions};
use settings::SeedQuerySetting;
use workspace::Workspace;
use workspace::searchable::Direction;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_SEARCH_SETANDFINDNEXT",
    "IDM_SEARCH_SETANDFINDPREV",
    "IDM_SEARCH_CLEAR_BOOKMARKS",
    "IDM_SEARCH_CUTMARKEDLINES",
    "IDM_SEARCH_COPYMARKEDLINES",
    "IDM_SEARCH_PASTEMARKEDLINES",
    "IDM_SEARCH_DELETEMARKEDLINES",
    "IDM_SEARCH_DELETEUNMARKEDLINES",
    "IDM_SEARCH_INVERSEMARKS",
];

/// `NppGUI::_fillFindWhatThreshold`'s default: a longer selection is not searched for.
const FILL_FIND_WHAT_THRESHOLD: usize = 1024;

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match name {
        "IDM_SEARCH_SETANDFINDNEXT" => select_and_find(Direction::Next, workspace, window, cx),
        "IDM_SEARCH_SETANDFINDPREV" => select_and_find(Direction::Prev, workspace, window, cx),
        _ => {
            let project = workspace.project().clone();
            let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
                return;
            };
            let editable = !editor.read(cx).read_only(cx);
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                return;
            };
            let before = carets(&editor, cx);
            let edits = bookmark_command(name, &project, &buffer, editable, cx);
            // Each line edit is a `SCI_REPLACETARGET`, which moves the selections as Scintilla
            // moves them (Notepad_plus.cpp:3140, 3157), not as Zed's anchors move.
            if !edits.is_empty() {
                let after = super::edit::moved_by(&before, &edits);
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges(after.into_iter().map(|(anchor, caret)| {
                            MultiBufferOffset(anchor)..MultiBufferOffset(caret)
                        }))
                    })
                });
            }
        }
    }
}

/// NppCommands.cpp:1636: the selection, or the word at the caret (`setSearchText`,
/// FindReplaceDlg.cpp:5701), becomes the search text, and the next or previous match is
/// selected with the current Find options as a Normal search (no regular expression). The search
/// bar takes the text but stays as it is, as Notepad++'s Find dialog stays hidden.
fn select_and_find(
    direction: Direction,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(bar) = workspace
        .active_pane()
        .read(cx)
        .toolbar()
        .read(cx)
        .item_of_type::<BufferSearchBar>()
    else {
        return;
    };
    let searched = bar.update(cx, |bar, cx| {
        let text = bar.query_suggestion(Some(SeedQuerySetting::Always), window, cx)?;
        if text.chars().count() > FILL_FIND_WHAT_THRESHOLD {
            return None;
        }
        let mut options = SearchOptions::NONE;
        for option in [SearchOptions::CASE_SENSITIVE, SearchOptions::WHOLE_WORD] {
            if bar.has_search_option(option) {
                options |= option;
            }
        }
        Some(bar.search(&text, Some(options), true, window, cx))
    });
    let Some(searched) = searched else { return };
    let bar = bar.downgrade();
    window
        .spawn(cx, async move |cx| {
            searched.await?;
            bar.update_in(cx, |bar, window, cx| {
                bar.select_match(direction, 1, window, cx)
            })
        })
        .detach_and_log_err(cx);
}

/// The editor's selections as (anchor, caret) offsets, in creation order.
fn carets(editor: &Entity<Editor>, cx: &mut App) -> Vec<(usize, usize)> {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        let mut all = editor.selections.all::<MultiBufferOffset>(&snapshot);
        all.sort_by_key(|s| s.id);
        all.into_iter()
            .map(|s| {
                if s.reversed {
                    (s.end.0, s.start.0)
                } else {
                    (s.start.0, s.end.0)
                }
            })
            .collect()
    })
}

/// The bookmarked rows of `buffer`, from Zed's bookmark store.
fn bookmarked_rows(
    project: &Entity<Project>,
    buffer: &Entity<Buffer>,
    cx: &mut App,
) -> BTreeSet<u32> {
    let snapshot = buffer.read(cx).text_snapshot();
    let all = snapshot.anchor_before(0)..snapshot.anchor_after(snapshot.len());
    project.read(cx).bookmark_store().update(cx, |store, cx| {
        store
            .bookmarks_for_buffer(buffer.clone(), all, &snapshot, cx)
            .into_iter()
            .map(|bookmark| bookmark.anchor.summary::<Point>(&snapshot).row)
            .collect()
    })
}

fn toggle_bookmarks(
    project: &Entity<Project>,
    buffer: &Entity<Buffer>,
    rows: impl IntoIterator<Item = u32>,
    cx: &mut App,
) {
    let snapshot = buffer.read(cx).text_snapshot();
    project.read(cx).bookmark_store().update(cx, |store, cx| {
        for row in rows {
            let anchor = snapshot.anchor_before(Point::new(row, 0));
            store.toggle_bookmark(buffer.clone(), anchor, String::new(), cx);
        }
    });
}

/// The Search > Bookmark line commands, as Notepad_plus.cpp performs them. A line's text
/// includes its line break, in the document's own ending (`getMarkedLine`, `SCI_LINELENGTH`);
/// the last line has none. Edits are one finalized buffer transaction, so one Undo reverts the
/// command and nothing else (`SCI_BEGINUNDOACTION`, Notepad_plus.cpp:3128-3136). A read-only document refuses the edits and nothing else
/// (Document.cxx:1485): bookmarks still go and Cut still copies, as `deleteMarkedline` removes the
/// bookmark before its refused `replaceTarget` (Notepad_plus.cpp:3144). Returns the edits made,
/// as sorted offset ranges of the text before.
fn bookmark_command(
    name: &str,
    project: &Entity<Project>,
    buffer: &Entity<Buffer>,
    editable: bool,
    cx: &mut App,
) -> Vec<(Range<usize>, String)> {
    let made = std::cell::RefCell::new(Vec::new());
    let marked = bookmarked_rows(project, buffer, cx);
    let (max_row, line_ending) = {
        let buffer = buffer.read(cx);
        (buffer.max_point().row, buffer.line_ending())
    };
    let line = |row: u32, cx: &App| -> Range<Point> {
        let buffer = buffer.read(cx);
        if row < max_row {
            Point::new(row, 0)..Point::new(row + 1, 0)
        } else {
            Point::new(row, 0)..Point::new(row, buffer.line_len(row))
        }
    };
    let text_of = |rows: &BTreeSet<u32>, cx: &App| -> String {
        let snapshot = buffer.read(cx).snapshot();
        rows.iter()
            .map(|row| {
                snapshot
                    .text_for_range(line(*row, cx))
                    .collect::<String>()
                    .replace('\n', line_ending.as_str())
            })
            .collect()
    };
    let edit = |edits: Vec<(Range<Point>, String)>, cx: &mut App| {
        if editable {
            let snapshot = buffer.read(cx).snapshot();
            let mut offsets: Vec<_> = edits
                .iter()
                .map(|(range, text)| {
                    (
                        range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot),
                        text.clone(),
                    )
                })
                .collect();
            offsets.sort_by_key(|(range, _)| range.start);
            *made.borrow_mut() = offsets;
            // Its own undo step (`SCI_BEGINUNDOACTION`), never grouped with typing around it.
            buffer.update(cx, |buffer, cx| {
                buffer.finalize_last_transaction();
                buffer.edit(edits, None, cx);
                buffer.finalize_last_transaction();
            });
        }
    };
    let delete = |rows: &BTreeSet<u32>, cx: &mut App| {
        let edits = rows
            .iter()
            .map(|row| (line(*row, cx), String::new()))
            .collect();
        edit(edits, cx);
    };
    match name {
        // NppCommands.cpp:1977 (`bookmarkClearAll`): this document's bookmarks only.
        "IDM_SEARCH_CLEAR_BOOKMARKS" => toggle_bookmarks(project, buffer, marked, cx),
        // NppCommands.cpp:2392 (`copyMarkedLines`, Notepad_plus.cpp:3041).
        "IDM_SEARCH_COPYMARKEDLINES" => {
            let text = text_of(&marked, cx);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        // NppCommands.cpp:2388 (`cutMarkedLines`, Notepad_plus.cpp:3058): copied, then deleted
        // with their bookmarks.
        "IDM_SEARCH_CUTMARKEDLINES" => {
            let text = text_of(&marked, cx);
            toggle_bookmarks(project, buffer, marked.iter().copied(), cx);
            delete(&marked, cx);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        // NppCommands.cpp:2396 (`pasteToMarkedLines`, Notepad_plus.cpp:3095): each bookmarked
        // line's text, without its line break, becomes the whole clipboard text.
        "IDM_SEARCH_PASTEMARKEDLINES" => {
            let Some(clipboard) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                return Vec::new();
            };
            let edits: Vec<_> = marked
                .iter()
                .map(|row| {
                    let len = buffer.read(cx).line_len(*row);
                    (
                        Point::new(*row, 0)..Point::new(*row, len),
                        clipboard.clone(),
                    )
                })
                .collect();
            edit(edits, cx);
        }
        // NppCommands.cpp:2400 (`deleteMarkedLines(true)`, Notepad_plus.cpp:3080).
        "IDM_SEARCH_DELETEMARKEDLINES" => {
            toggle_bookmarks(project, buffer, marked.iter().copied(), cx);
            delete(&marked, cx);
        }
        // NppCommands.cpp:2404 (`deleteMarkedLines(false)`).
        "IDM_SEARCH_DELETEUNMARKEDLINES" => {
            let unmarked = (0..=max_row).filter(|row| !marked.contains(row)).collect();
            delete(&unmarked, cx);
        }
        // NppCommands.cpp:2408 (`inverseMarks`, Notepad_plus.cpp:3149): every line's bookmark
        // flips.
        "IDM_SEARCH_INVERSEMARKS" => toggle_bookmarks(project, buffer, 0..=max_row, cx),
        _ => {}
    }
    made.into_inner()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use editor::{Editor, MultiBufferOffset};
    use gpui::{ClipboardItem, Entity, Focusable as _, TestAppContext, WindowHandle};
    use workspace::{MultiWorkspace, Workspace};

    use super::super::file::tests::{active_editor, run, window_with_files};

    fn buffer(cx: &mut TestAppContext, editor: &Entity<Editor>) -> Entity<language::Buffer> {
        editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        })
    }

    fn marked(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> BTreeSet<u32> {
        let editor = active_editor(cx, workspace);
        let buffer = buffer(cx, &editor);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        cx.update(|cx| super::bookmarked_rows(&project, &buffer, cx))
    }

    fn mark(cx: &mut TestAppContext, workspace: &Entity<Workspace>, rows: &[u32]) {
        let editor = active_editor(cx, workspace);
        let buffer = buffer(cx, &editor);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        cx.update(|cx| super::toggle_bookmarks(&project, &buffer, rows.iter().copied(), cx));
    }

    /// The text after `name` with `rows` bookmarked, the bookmarks after it, and the text after
    /// one Undo.
    async fn after(
        cx: &mut TestAppContext,
        text: &str,
        rows: &[u32],
        name: &str,
    ) -> (String, BTreeSet<u32>, String) {
        let (window, workspace) = window_with_files(cx, &[("m.txt", text)]).await;
        mark(cx, &workspace, rows);
        run(cx, window, &workspace, name);
        let editor = active_editor(cx, &workspace);
        let edited = editor.read_with(cx, |editor, cx| editor.text(cx));
        let bookmarks = marked(cx, &workspace);
        undo(cx, window, &editor);
        let undone = editor.read_with(cx, |editor, cx| editor.text(cx));
        (edited, bookmarks, undone)
    }

    fn undo(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.undo(&editor::actions::Undo, window, cx)
                })
            })
            .expect("window");
    }

    const TEXT: &str = "one\ntwo\nthree\nfour";

    /// Notepad_plus.cpp:3041-3165, per command: the text after it from TEXT with the given rows
    /// bookmarked, and the bookmarks left.
    #[gpui::test]
    async fn bookmark_line_commands_edit_as_notepad_plus_plus(cx: &mut TestAppContext) {
        let cases: &[(&str, &[u32], &str, &[u32])] = &[
            ("IDM_SEARCH_DELETEMARKEDLINES", &[1, 3], "one\nthree\n", &[]),
            (
                "IDM_SEARCH_DELETEUNMARKEDLINES",
                &[1, 3],
                "two\nfour",
                &[0, 1],
            ),
            ("IDM_SEARCH_DELETEUNMARKEDLINES", &[0], "one\n", &[0]),
            ("IDM_SEARCH_CUTMARKEDLINES", &[0, 2], "two\nfour", &[]),
            ("IDM_SEARCH_INVERSEMARKS", &[1], TEXT, &[0, 2, 3]),
            ("IDM_SEARCH_CLEAR_BOOKMARKS", &[0, 2], TEXT, &[]),
            ("IDM_SEARCH_COPYMARKEDLINES", &[1, 3], TEXT, &[1, 3]),
        ];
        for (name, rows, text, left) in cases {
            let (edited, bookmarks, undone) = after(cx, TEXT, rows, name).await;
            assert_eq!(edited, *text, "{name} on {rows:?}");
            assert_eq!(
                bookmarks,
                left.iter().copied().collect(),
                "{name} bookmarks"
            );
            assert_eq!(undone, TEXT, "{name}: one Undo restores the text");
        }
    }

    /// Copy and Cut put each bookmarked line on the clipboard with its line break; the last line
    /// has none.
    #[gpui::test]
    async fn copy_and_cut_bookmarked_lines_fill_the_clipboard(cx: &mut TestAppContext) {
        after(cx, TEXT, &[1, 3], "IDM_SEARCH_COPYMARKEDLINES").await;
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(clipboard.as_deref(), Some("two\nfour"));
        after(cx, TEXT, &[0, 2], "IDM_SEARCH_CUTMARKEDLINES").await;
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(clipboard.as_deref(), Some("one\nthree\n"));
    }

    /// Notepad_plus.cpp:3095: each bookmarked line's text is replaced by the clipboard.
    #[gpui::test]
    async fn paste_replaces_each_bookmarked_line(cx: &mut TestAppContext) {
        cx.write_to_clipboard(ClipboardItem::new_string("X".into()));
        let (edited, bookmarks, undone) =
            after(cx, TEXT, &[0, 3], "IDM_SEARCH_PASTEMARKEDLINES").await;
        assert_eq!(edited, "X\ntwo\nthree\nX");
        assert_eq!(bookmarks, [0, 3].into_iter().collect());
        assert_eq!(undone, TEXT);
    }

    /// `replaceMarkedline` (Notepad_plus.cpp:3157) replaces each line as one target, last line
    /// first: a caret inside a replaced line goes to its start, and one after it moves by the
    /// difference (`SCI_REPLACETARGET`, scintilla/src/Editor.cxx:5916; Selection.cxx:54-82).
    #[gpui::test]
    async fn paste_to_bookmarked_lines_moves_carets_as_scintilla_does(cx: &mut TestAppContext) {
        cx.write_to_clipboard(ClipboardItem::new_string("X".into()));
        let (window, workspace) = window_with_files(cx, &[("p.txt", TEXT)]).await;
        mark(cx, &workspace, &[1, 3]);
        let editor = active_editor(cx, &workspace);
        let carets = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, _, cx| {
                    editor.update(cx, |editor, cx| {
                        let snapshot = editor.display_snapshot(cx);
                        editor
                            .selections
                            .all::<MultiBufferOffset>(&snapshot)
                            .into_iter()
                            .map(|s| (s.start.0, s.end.0))
                            .collect::<Vec<_>>()
                    })
                })
                .expect("window")
        };
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            MultiBufferOffset(6)..MultiBufferOffset(6),
                            MultiBufferOffset(10)..MultiBufferOffset(10),
                        ])
                    });
                })
            })
            .expect("window");
        run(cx, window, &workspace, "IDM_SEARCH_PASTEMARKEDLINES");
        let text = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_eq!(text, "one\nX\nthree\nX");
        assert_eq!(carets(cx), vec![(4, 4), (8, 8)]);
    }

    /// The command is its own undo step (Notepad_plus.cpp:3128-3136, `SCI_BEGINUNDOACTION`):
    /// typing just before or after it is never grouped with it, even within Zed's group interval.
    #[gpui::test]
    async fn a_bookmark_line_command_is_its_own_undo_step(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("u.txt", TEXT)]).await;
        mark(cx, &workspace, &[1]);
        let editor = active_editor(cx, &workspace);
        buffer(cx, &editor).update(cx, |buffer, _| {
            buffer.set_group_interval(std::time::Duration::from_secs(3600))
        });
        let type_text = |cx: &mut TestAppContext, text: &str| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| editor.insert(text, window, cx))
                })
                .expect("window");
            cx.run_until_parked();
        };
        let text = |cx: &mut TestAppContext| editor.read_with(cx, |editor, cx| editor.text(cx));
        type_text(cx, "x");
        run(cx, window, &workspace, "IDM_SEARCH_DELETEMARKEDLINES");
        type_text(cx, "y");
        assert_eq!(text(cx), "xyone\nthree\nfour");
        undo(cx, window, &editor);
        assert_eq!(text(cx), "xone\nthree\nfour", "typing after stays apart");
        undo(cx, window, &editor);
        assert_eq!(
            text(cx),
            "xone\ntwo\nthree\nfour",
            "typing before stays apart"
        );
    }

    /// A read-only document keeps its text: Scintilla refuses the edits (Document.cxx:1485), but
    /// `deleteMarkedline` removes the bookmark first (Notepad_plus.cpp:3144) and Cut still fills
    /// the clipboard (Notepad_plus.cpp:3077).
    #[gpui::test]
    async fn bookmark_line_commands_leave_a_read_only_document_unedited(cx: &mut TestAppContext) {
        let cases: &[(&str, &[u32])] = &[
            ("IDM_SEARCH_CUTMARKEDLINES", &[]),
            ("IDM_SEARCH_DELETEMARKEDLINES", &[]),
            ("IDM_SEARCH_DELETEUNMARKEDLINES", &[1, 3]),
            ("IDM_SEARCH_PASTEMARKEDLINES", &[1, 3]),
        ];
        for (name, left) in cases {
            cx.write_to_clipboard(ClipboardItem::new_string("X".into()));
            let (window, workspace) = window_with_files(cx, &[("r.txt", TEXT)]).await;
            mark(cx, &workspace, &[1, 3]);
            let editor = active_editor(cx, &workspace);
            buffer(cx, &editor).update(cx, |buffer, cx| {
                buffer.set_capability(language::Capability::Read, cx)
            });
            run(cx, window, &workspace, name);
            let text = editor.read_with(cx, |editor, cx| editor.text(cx));
            assert_eq!(text, TEXT, "{name} edits a read-only document");
            assert_eq!(
                marked(cx, &workspace),
                left.iter().copied().collect(),
                "{name} bookmarks"
            );
            let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
            let expected = if *name == "IDM_SEARCH_CUTMARKEDLINES" {
                "two\nfour"
            } else {
                "X"
            };
            assert_eq!(clipboard.as_deref(), Some(expected), "{name} clipboard");
        }
    }

    /// NppCommands.cpp:1636: the selection is searched for, and the next or previous match is
    /// selected, wrapping at the end.
    #[gpui::test]
    async fn select_and_find_selects_the_next_and_previous_match(cx: &mut TestAppContext) {
        cx.update(|cx| {
            search::init(cx);
            crate::add_search_bars(cx);
        });
        let (window, workspace) = window_with_files(cx, &[("s.txt", "cat dog cat bird Cat")]).await;
        let editor = active_editor(cx, &workspace);
        let selected = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, _, cx| {
                    editor.update(cx, |editor, cx| {
                        let snapshot = editor.display_snapshot(cx);
                        let range = editor
                            .selections
                            .newest::<MultiBufferOffset>(&snapshot)
                            .range();
                        range.start.0..range.end.0
                    })
                })
                .expect("window")
        };
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    window.focus(&editor.focus_handle(cx), cx);
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(3)])
                    });
                })
            })
            .expect("window");
        cx.run_until_parked();
        run(cx, window, &workspace, "IDM_SEARCH_SETANDFINDNEXT");
        assert_eq!(selected(cx), 8..11);
        // Matching ignores case, as Notepad++'s default options do.
        run(cx, window, &workspace, "IDM_SEARCH_SETANDFINDNEXT");
        assert_eq!(selected(cx), 17..20);
        run(cx, window, &workspace, "IDM_SEARCH_SETANDFINDPREV");
        assert_eq!(selected(cx), 8..11);
        // With a caret and no selection, the word at the caret.
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([MultiBufferOffset(5)..MultiBufferOffset(5)])
                    });
                })
            })
            .expect("window");
        run(cx, window, &workspace, "IDM_SEARCH_SETANDFINDNEXT");
        assert_eq!(selected(cx), 4..7, "dog wraps around to itself");
        let bar_hidden = workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_pane()
                .read(cx)
                .toolbar()
                .read(cx)
                .item_of_type::<search::BufferSearchBar>()
                .is_some_and(|bar| bar.read(cx).is_dismissed())
        });
        assert!(bar_hidden, "the search bar stays hidden");
    }
}
