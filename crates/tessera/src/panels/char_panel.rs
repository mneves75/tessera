//! The Character Panel (07-panels, CHAR-*): the 256 bytes of the active document's code page
//! with value, hex, character and HTML forms (`npp_core::char_panel`); a double click inserts a
//! cell. Sources: `ansiCharPanel.cpp` and `asciiListView.cpp` at v8.9.9.

use editor::Editor;
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription,
    WeakEntity, Window, prelude::*, px,
};
use npp_core::char_panel::{self as cp, COLUMNS, Column};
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

    /// Replaces the active document's selection with `column`'s insertion for `byte` and focuses
    /// the document (CHAR-INS-1); an edit, so undo and the save path stay the editor's.
    fn insert(&mut self, byte: u8, column: Column, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor(cx) else {
            return;
        };
        let code_page = self.code_page(cx);
        let rows = cp::rows(code_page);
        let text = cp::insertion(&rows[byte as usize], column, code_page);
        editor.update(cx, |editor, cx| editor.insert(&text, window, cx));
        window.focus(&editor.focus_handle(cx), cx);
    }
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
        let header = h_flex().children(COLUMNS.map(|column| {
            div()
                .w(width(column))
                .flex_none()
                .child(Label::new(column.title()).size(LabelSize::Small))
        }));
        v_flex()
            .key_context("CharacterPanel")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .child(header)
            .child(
                v_flex()
                    .id("char-rows")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows.into_iter().map(|row| {
                        let byte = row.byte;
                        h_flex().children(COLUMNS.map(|column| {
                            div()
                                .id(("char-cell", byte as usize * COLUMNS.len() + column as usize))
                                .w(width(column))
                                .flex_none()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(
                                    Label::new(row.cell(column).to_owned()).size(LabelSize::Small),
                                )
                                .on_click(cx.listener(
                                    move |panel, event: &ClickEvent, window, cx| {
                                        if event.click_count() == 2 {
                                            panel.insert(byte, column, window, cx);
                                        }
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
