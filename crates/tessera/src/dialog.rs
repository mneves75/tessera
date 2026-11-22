//! Tessera's modal dialogs (docs/spec/06-commands.md, CMD-DIALOG-1): Notepad++'s `StaticDialog`s
//! drawn as Zed workspace modals. A dialog is a view that implements `ModalView`, opened with
//! [`open`]; it builds its fields and frame from the pieces here, so the Column Editor and the
//! hash dialogs look and behave alike. Enter is `menu::Confirm` and Escape `menu::Cancel` (the base
//! keymap's), Tab and ⇧Tab move between the fields ([`next_field`]).

use editor::Editor;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Pixels, SharedString, Size, Window,
};
use ui::{Button, Color, Label, LabelSize, ToggleState, h_flex, prelude::*, v_flex};
use workspace::{ModalView, Workspace};

/// Opens `build`'s dialog over `workspace`, closing any other.
pub(crate) fn open<V: ModalView>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
) {
    workspace.toggle_modal(window, cx, build);
}

/// A one-line field holding `text`.
pub(crate) fn field(text: &str, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        editor.set_text(text, window, cx);
        editor
    })
}

/// A text box of several lines, like Notepad++'s multi-line edit controls; a read-only one shows
/// a result. Enter starts a new line in it.
pub(crate) fn text_box(read_only: bool, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut editor = Editor::multi_line(window, cx);
        editor.set_show_gutter(false, cx);
        editor.set_read_only(read_only);
        editor
    })
}

/// A field's text.
pub(crate) fn text(field: &Entity<Editor>, cx: &App) -> String {
    field.read(cx).text(cx)
}

/// The dialog's frame: `title` over its body. The caller adds the rows and its actions.
pub(crate) fn frame(key_context: &'static str, title: &str, cx: &App) -> Div {
    v_flex()
        .key_context(key_context)
        .w(rems(30.))
        .p_3()
        .gap_2()
        .elevation_3(cx)
        .child(Label::new(title.to_string()).size(LabelSize::Large))
}

pub(crate) fn panel_frame(
    key_context: &'static str,
    title: &str,
    preferred: Size<Pixels>,
    window: &Window,
    cx: &App,
) -> Div {
    let viewport = window.viewport_size();
    // The workspace positions modals five rems from the top. Leave a margin on the other edges.
    let width = preferred.width.min((viewport.width - px(24.)).max(px(0.)));
    let height = preferred
        .height
        .min((viewport.height - window.rem_size() * 6.).max(px(0.)));
    frame(key_context, title, cx).w(width).h(height)
}

/// `label` beside `child`, the dialog's label column first.
pub(crate) fn row(label: &str, child: impl IntoElement) -> Div {
    h_flex()
        .gap_2()
        .child(div().w(rems(8.)).child(Label::new(label.to_string())))
        .child(div().flex_1().child(child))
}

/// A field drawn in a box.
pub(crate) fn boxed(field: &Entity<Editor>, cx: &App) -> Div {
    div()
        .px_1()
        .border_1()
        .rounded_sm()
        .border_color(cx.theme().colors().border)
        .child(field.clone())
}

/// A text box drawn in a box of a few lines.
pub(crate) fn boxed_area(text_box: &Entity<Editor>, cx: &App) -> Div {
    boxed(text_box, cx).h(rems(6.))
}

/// One choice of a group, drawn selected when it is (a radio button or a combo box entry).
pub(crate) fn choice(id: impl Into<SharedString>, label: &str, selected: bool) -> Button {
    Button::new(id.into(), label.to_string()).toggle_state(selected)
}

/// A checkbox.
pub(crate) fn check(id: &'static str, label: &str, checked: bool) -> ui::Checkbox {
    ui::Checkbox::new(id, ToggleState::from(checked)).label(label.to_string())
}

/// The error line under the fields, when there is one.
pub(crate) fn error(message: Option<&SharedString>) -> Option<AnyElement> {
    message.map(|message| {
        Label::new(message.clone())
            .color(Color::Error)
            .into_any_element()
    })
}

/// The field after the focused one in `fields` (before it when `back`), wrapping around.
pub(crate) fn next_field(fields: &[FocusHandle], back: bool, window: &mut Window, cx: &mut App) {
    if fields.is_empty() {
        return;
    }
    let at = fields
        .iter()
        .position(|field| field.contains_focused(window, cx))
        .unwrap_or(0);
    let next = if back {
        (at + fields.len() - 1) % fields.len()
    } else {
        (at + 1) % fields.len()
    };
    window.focus(&fields[next], cx);
}
