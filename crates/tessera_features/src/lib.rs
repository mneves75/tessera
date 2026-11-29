//! Tessera's features that Agents Notes shares (plan U6 & U15, KTD10): each module holds a
//! feature's cross-platform logic, and each app keeps its own commands, menus and keys for it.

pub mod clipboard_history;
pub mod document_map;
pub mod find;
pub mod outline;
pub mod text_tools;

#[cfg(test)]
mod test_support {
    use editor::{Editor, MultiBufferOffset};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    /// A window whose root view is a full editor holding `text`, over the base theme.
    pub(crate) fn editor_with<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Editor>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let text = text.to_owned();
        cx.add_window_view(move |window, cx| {
            let mut editor = Editor::multi_line(window, cx);
            editor.set_text(text, window, cx);
            editor
        })
    }

    /// Selects `ranges` (byte offsets) in `editor`, the last one newest.
    pub(crate) fn select(
        editor: &Entity<Editor>,
        ranges: &[std::ops::Range<usize>],
        cx: &mut VisualTestContext,
    ) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges(
                    ranges
                        .iter()
                        .map(|r| MultiBufferOffset(r.start)..MultiBufferOffset(r.end)),
                );
            });
        });
    }

    /// The newest selection of `editor`, as byte offsets.
    pub(crate) fn newest(
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> std::ops::Range<usize> {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let s = editor.selections.newest::<MultiBufferOffset>(&snapshot);
            s.start.0..s.end.0
        })
    }
}
