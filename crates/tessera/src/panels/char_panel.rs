//! The Character Panel (07-panels, CHAR-*): the 256 bytes of the active document's code page
//! with value, hex, character and HTML forms (`npp_core::char_panel`); a double click inserts a
//! cell. Sources: `ansiCharPanel.cpp` and `asciiListView.cpp` at v8.9.9.

use editor::{Editor, MultiBufferOffset, ToOffset as _};
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle,
    Subscription, WeakEntity, Window, prelude::*, px,
};
use npp_core::char_panel::{self as cp, COLUMNS, Column};
use npp_core::doc::{Applied, Eol};
use ui::{IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

gpui::actions!(tessera, [ToggleCharacterPanel]);

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| CharacterPanel::new(weak, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleCharacterPanel, window, cx| {
        super::toggle::<CharacterPanel>(workspace, window, cx);
    });
}

pub struct CharacterPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The row a click selected, which Enter inserts (CHAR-INS-3).
    selected: Option<u8>,
    /// Keeps the selected row in view as the arrow keys move it.
    scroll: ScrollHandle,
    position: DockPosition,
    _workspace_events: Option<Subscription>,
}

impl CharacterPanel {
    fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        // Switching documents redraws the rows in the new document's code page
        // (`switchEncoding`, ansiCharPanel.cpp:41-45).
        let events = workspace
            .upgrade()
            .map(|w| cx.subscribe(&w, |_, _, _: &workspace::Event, cx| cx.notify()));
        Self {
            workspace,
            focus: cx.focus_handle(),
            selected: None,
            scroll: ScrollHandle::new(),
            position: DockPosition::Right,
            _workspace_events: events,
        }
    }

    fn editor(&self, cx: &App) -> Option<Entity<Editor>> {
        self.workspace
            .upgrade()?
            .read(cx)
            .active_item_as::<Editor>(cx)
    }

    /// The active document's character set, `None` without one (a Unicode document, or ANSI
    /// with no set chosen).
    fn code_page(&self, cx: &App) -> Option<u32> {
        let buffer = self.editor(cx)?.read(cx).buffer().read(cx).as_singleton()?;
        let (format, _) = crate::documents::global(cx)?.format_of(&buffer, cx)?;
        Some(format?.code_page?.number())
    }

    /// Selects `byte`'s row and scrolls it into view (CHAR-INS-4).
    fn select_row(&mut self, byte: u8, cx: &mut Context<Self>) {
        self.selected = Some(byte);
        self.scroll.scroll_to_item(byte as usize);
        cx.notify();
    }

    /// Replaces the active document's selection with `column`'s insertion for `byte` and focuses
    /// the document (CHAR-INS-1); an edit, so undo and the save path stay the editor's.
    fn insert(&mut self, byte: u8, column: Column, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor(cx) else {
            return;
        };
        let code_page = self.code_page(cx);
        let rows = cp::rows(code_page);
        let text = cp::insertion(&rows[byte as usize], column, code_page);
        let byte_break = match (column, byte) {
            (Column::Character, b'\r') => Some(Eol::Mac),
            (Column::Character, b'\n') => Some(Eol::Unix),
            _ => None,
        };
        if !byte_break.is_some_and(|eol| insert_break(&editor, eol, window, cx)) {
            editor.update(cx, |editor, cx| editor.insert(&text, window, cx));
        }
        window.focus(&editor.focus_handle(cx), cx);
    }
}

/// Replaces every selection with one break written as `eol` whatever the document's EOL mode,
/// as `insertChar`'s `SCI_ADDTEXT` adds the byte itself (ansiCharPanel.cpp:163-194, CHAR-INS-2)
/// and as typed text goes to every selection: Zed's buffer holds LF breaks only, so the breaks go
/// in as one edit of the Notepad++ view, and every caret follows its byte. A locked editor (Edit ›
/// Read-Only, or an encoding reinterpretation in progress) takes nothing, as typing does not.
/// `false` when the editor shows no document Tessera keeps a format for.
fn insert_break(editor: &Entity<Editor>, eol: Eol, window: &mut Window, cx: &mut App) -> bool {
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return false;
    };
    let Some(documents) = crate::documents::global(cx) else {
        return false;
    };
    let Some((Some(format), _)) = documents.format_of(&buffer, cx) else {
        return false;
    };
    if editor.read(cx).read_only(cx) {
        return true;
    }
    // Zed keeps the selections sorted and disjoint.
    let ranges: Vec<(usize, usize)> = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor
            .selections
            .all_anchors(&display)
            .iter()
            .map(|selection| {
                let (a, b) = (
                    selection.start.to_offset(&snapshot).0,
                    selection.end.to_offset(&snapshot).0,
                );
                (a.min(b), a.max(b))
            })
            .collect()
    });
    // Where offset `at` of the old text lands: each selection wholly before it is replaced by
    // one byte.
    let moved = |at: usize| {
        ranges
            .iter()
            .filter(|&&(_, end)| end <= at)
            .fold(at, |at, &(start, end)| at - (end - start) + 1)
    };
    let mode = format.eol.unwrap_or(Eol::Unix);
    let mut exceptions: Vec<(usize, Eol)> = format
        .exceptions
        .iter()
        .filter(|&&(at, _)| !ranges.iter().any(|&(start, end)| start <= at && at < end))
        .map(|&(at, ending)| (moved(at), ending))
        .collect();
    // Each new break sits where its selection started, after the earlier selections' breaks.
    let breaks: Vec<usize> = ranges
        .iter()
        .scan(0usize, |removed, &(start, end)| {
            let at = start - *removed;
            *removed += end - start;
            Some(at)
        })
        .enumerate()
        .map(|(earlier, at)| at + earlier)
        .collect();
    if eol != mode {
        exceptions.extend(breaks.iter().map(|&at| (at, eol)));
    }
    exceptions.sort_by_key(|&(at, _)| at);
    let applied = Applied {
        edits: ranges
            .iter()
            .map(|&(start, end)| (start..end, "\n".to_owned()))
            .collect(),
        exceptions,
    };
    let based_on = buffer.read(cx).text_snapshot();
    if let Err(refusal) = documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx) {
        log::info!("Character Panel: {refusal}");
        return true;
    }
    editor.update(cx, |editor, cx| {
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select_ranges(breaks.iter().map(|&at| {
                let after = MultiBufferOffset(at + 1);
                after..after
            }))
        });
    });
    true
}

fn width(column: Column) -> gpui::Pixels {
    // ansiCharPanel.cpp:62-67
    px(match column {
        Column::Value | Column::Hex => 45.,
        Column::Character => 70.,
        Column::HtmlName => 90.,
        Column::HtmlDecimal => 100.,
        Column::HtmlHex => 120.,
    })
}

impl EventEmitter<PanelEvent> for CharacterPanel {}

impl Focusable for CharacterPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CharacterPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = cp::rows(self.code_page(cx));
        let selected = cx.theme().colors().element_selected;
        let header = h_flex().children(COLUMNS.map(|column| {
            div()
                .w(width(column))
                .flex_none()
                .child(Label::new(column.title()).size(LabelSize::Small))
        }));
        v_flex()
            .key_context("CharacterPanel")
            .track_focus(&self.focus)
            // Enter inserts the selected row's character (ansiCharPanel.cpp:123-135); the arrow
            // keys move the selection, as in the report list view it is (ListView.cpp:41-50).
            .on_key_down(
                cx.listener(|panel, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    match (event.keystroke.key.as_str(), panel.selected) {
                        ("enter", Some(byte)) => panel.insert(byte, Column::Character, window, cx),
                        ("down", None) | ("up", None) => panel.select_row(0, cx),
                        ("down", Some(byte)) => panel.select_row(byte.saturating_add(1), cx),
                        ("up", Some(byte)) => panel.select_row(byte.saturating_sub(1), cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .p_2()
            .child(header)
            .child(
                v_flex()
                    .id("char-rows")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows.into_iter().map(|row| {
                        let byte = row.byte;
                        h_flex()
                            .when(self.selected == Some(byte), |this| this.bg(selected))
                            .children(COLUMNS.map(|column| {
                                div()
                                    .id((
                                        "char-cell",
                                        byte as usize * COLUMNS.len() + column as usize,
                                    ))
                                    .debug_selector(move || {
                                        format!("char-{byte}-{}", column as usize)
                                    })
                                    .w(width(column))
                                    .flex_none()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(
                                        Label::new(row.cell(column).to_owned())
                                            .size(LabelSize::Small),
                                    )
                                    .on_click(cx.listener(
                                        move |panel, event: &ClickEvent, window, cx| {
                                            panel.selected = Some(byte);
                                            window.focus(&panel.focus, cx);
                                            if event.click_count() == 2 {
                                                panel.insert(byte, column, window, cx);
                                            }
                                            cx.notify();
                                        },
                                    ))
                            }))
                    })),
            )
    }
}

impl Panel for CharacterPanel {
    fn persistent_name() -> &'static str {
        "CharacterPanel"
    }

    fn panel_key() -> &'static str {
        "CharacterPanel"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> gpui::Pixels {
        px(480.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Hash)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Character Panel")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(ToggleCharacterPanel)
    }

    fn activation_priority(&self) -> u32 {
        16
    }
}

#[cfg(test)]
mod tests {
    use super::super::command;
    use super::*;

    /// Opens `a.txt` holding `text`, shows the Character Panel and returns it with the editor.
    async fn shown_panel(
        cx: &mut gpui::TestAppContext,
        text: &str,
    ) -> (
        tempfile::TempDir,
        Entity<Editor>,
        Entity<CharacterPanel>,
        gpui::VisualTestContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&file, text).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![file.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("a.txt is open");
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        let id = command("IDM_EDIT_CHAR_PANEL");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        let panel = workspace
            .read_with(&cx, |w, cx| w.panel::<CharacterPanel>(cx))
            .expect("the panel is registered");
        (folder, editor, panel, cx)
    }

    fn select(
        editor: &Entity<Editor>,
        range: std::ops::Range<usize>,
        cx: &mut gpui::VisualTestContext,
    ) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    editor::MultiBufferOffset(range.start)..editor::MultiBufferOffset(range.end)
                ])
            });
        });
    }

    /// CHAR-INS-2: the Character column inserts the byte itself, so CR stays a lone CR in an LF
    /// document and LF a lone LF (`insertChar`, ansiCharPanel.cpp:163-194, `SCI_ADDTEXT`).
    #[gpui::test]
    async fn the_character_column_inserts_a_break_byte_as_it_is(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_panel(cx, "xy\n").await;
        let cx = &mut cx;
        select(&editor, 0..1, cx);
        panel.update_in(cx, |p, window, cx| {
            p.insert(b'\r', Column::Character, window, cx)
        });
        cx.run_until_parked();
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        let documents = cx.update(|_, cx| crate::documents::global(cx).expect("the registry"));
        let format = cx
            .update(|_, cx| documents.format_of(&buffer, cx))
            .and_then(|(format, _)| format)
            .expect("a format");
        assert_eq!(editor.read_with(cx, |editor, cx| editor.text(cx)), "\ny\n");
        assert_eq!(format.eol, Some(npp_core::doc::Eol::Unix));
        assert_eq!(
            format.exceptions,
            [(0, npp_core::doc::Eol::Mac)],
            "the break is a lone CR"
        );
        let caret = editor.update(cx, |editor, cx| {
            use editor::ToOffset as _;
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .selections
                .newest_anchor()
                .head()
                .to_offset(&snapshot)
                .0
        });
        assert_eq!(caret, 1, "the caret follows the byte");
    }

    /// CHAR-INS-2: with several selections, the break byte replaces each, as typed text does,
    /// each a lone CR, and every caret follows its byte.
    #[gpui::test]
    async fn a_break_byte_goes_to_every_selection(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_panel(cx, "xyz\n").await;
        let cx = &mut cx;
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    MultiBufferOffset(0)..MultiBufferOffset(0),
                    MultiBufferOffset(1)..MultiBufferOffset(2),
                ])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        panel.update_in(cx, |p, window, cx| {
            p.insert(b'\r', Column::Character, window, cx)
        });
        cx.run_until_parked();
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        let documents = cx.update(|_, cx| crate::documents::global(cx).expect("the registry"));
        let format = cx
            .update(|_, cx| documents.format_of(&buffer, cx))
            .and_then(|(format, _)| format)
            .expect("a format");
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "\nx\nz\n"
        );
        let mac = npp_core::doc::Eol::Mac;
        assert_eq!(
            format.exceptions,
            [(0, mac), (2, mac)],
            "each break a lone CR"
        );
        let carets = editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .selections
                .all_anchors(&editor.display_snapshot(cx))
                .iter()
                .map(|s| s.head().to_offset(&snapshot).0)
                .collect::<Vec<_>>()
        });
        assert_eq!(carets, [1, 3], "every caret follows its byte");
    }

    /// CHAR-INS-2: while the editor is locked (an encoding reinterpretation sets the lock),
    /// neither a break byte nor another character goes in.
    #[gpui::test]
    async fn a_locked_editor_takes_no_character(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_panel(cx, "xy\n").await;
        let cx = &mut cx;
        select(&editor, 0..1, cx);
        editor.update(cx, |editor, _| editor.set_read_only(true));
        for &byte in b"\rA" {
            panel.update_in(cx, |p, window, cx| {
                p.insert(byte, Column::Character, window, cx)
            });
            cx.run_until_parked();
        }
        assert_eq!(editor.read_with(cx, |editor, cx| editor.text(cx)), "xy\n");
    }

    /// CHAR-INS-3: a click selects a row; Enter inserts its character (ansiCharPanel.cpp:123-135).
    #[gpui::test]
    async fn enter_inserts_the_selected_rows_character(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_panel(cx, "xy\n").await;
        let cx = &mut cx;
        select(&editor, 0..1, cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        // Byte 5's Value cell, a row on screen: Enter inserts the character all the same.
        let cell = cx
            .debug_bounds("char-5-0")
            .expect("the row is rendered")
            .center();
        cx.simulate_click(cell, gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |editor, cx| editor.text(cx)), "xy\n");
        panel.update_in(cx, |panel, window, cx| {
            window.focus(&panel.focus_handle(cx), cx)
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "\u{5}y\n"
        );
    }

    /// CHAR-INS-4: the arrow keys move the row selection, clamped to the 256 rows, as a Windows
    /// report list view's do (`ListView.cpp:41-50`); Enter then inserts the new row's character.
    #[gpui::test]
    async fn arrow_keys_move_the_row_selection(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_panel(cx, "xy\n").await;
        let cx = &mut cx;
        select(&editor, 0..1, cx);
        panel.update_in(cx, |panel, window, cx| {
            window.focus(&panel.focus_handle(cx), cx)
        });
        // No row yet: Down selects the first.
        cx.simulate_keystrokes("down");
        assert_eq!(panel.read_with(cx, |panel, _| panel.selected), Some(0));
        cx.simulate_keystrokes("up");
        assert_eq!(panel.read_with(cx, |panel, _| panel.selected), Some(0));
        panel.update(cx, |panel, _| panel.selected = Some(5));
        cx.simulate_keystrokes("down down up");
        assert_eq!(panel.read_with(cx, |panel, _| panel.selected), Some(6));
        panel.update(cx, |panel, _| panel.selected = Some(255));
        cx.simulate_keystrokes("down");
        assert_eq!(panel.read_with(cx, |panel, _| panel.selected), Some(255));
        cx.simulate_keystrokes("up up enter");
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "\u{fd}y\n"
        );
    }

    /// CHAR-PANEL-1, CHAR-INS-1: Edit > Character Panel shows the panel; a double click on a
    /// character inserts it over the selection and on another column inserts that cell's text;
    /// the command hides the panel.
    #[gpui::test]
    async fn the_character_panel_inserts_characters_and_cells(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&file, "xy\n").expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![file.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("a.txt is open");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);

        let id = command("IDM_EDIT_CHAR_PANEL");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(workspace.read_with(cx, super::super::is_shown::<CharacterPanel>));
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<CharacterPanel>(cx))
            .expect("the panel is registered");
        // An ANSI document without a character set reads as CP_ACP (1252).
        assert_eq!(panel.read_with(cx, |p, cx| p.code_page(cx)), None);

        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([editor::MultiBufferOffset(0)..editor::MultiBufferOffset(1)])
            });
        });
        panel.update_in(cx, |p, window, cx| {
            p.insert(0x80, Column::Character, window, cx);
            p.insert(0x80, Column::HtmlName, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "€&euro;y\n"
        );

        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(!workspace.read_with(cx, super::super::is_shown::<CharacterPanel>));
    }
}
