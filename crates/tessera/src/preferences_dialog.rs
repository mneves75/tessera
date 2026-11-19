//! Settings > Preferences... (`IDM_SETTING_PREFERENCE`, `NppCommands.cpp:3509-3519`; chapter
//! `docs/spec/08-preferences.md`): Notepad++'s page list, the controls Tessera performs, and the
//! other fields of each page shown disabled with the reason. Each change is written to
//! `config.xml` through the settings door and applied at once, as Notepad++'s sub-dialogs apply
//! each control when it changes (`preferenceDlg.cpp`).

use gpui::{App, DismissEvent, EventEmitter, FocusHandle, Focusable, Render};
use npp_core::preferences::{self, Control, Kind, PAGES};
use ui::{Button, Checkbox, Label, LabelSize, ListItem, ToggleState, Tooltip, prelude::*};
use workspace::{ModalView, Workspace};

use crate::preferences::Preferences;

pub struct PreferencesDialog {
    focus: FocusHandle,
    page: usize,
}

impl PreferencesDialog {
    /// `IDM_SETTING_PREFERENCE`: `doDialog` shows the one dialog.
    pub fn show(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        workspace.toggle_modal(window, cx, |_, cx| PreferencesDialog {
            focus: cx.focus_handle(),
            page: 0,
        });
    }

    pub fn select_page(&mut self, page: usize, cx: &mut Context<Self>) {
        self.page = page.min(PAGES.len() - 1);
        cx.notify();
    }

    /// A click on `control` of the current page (`step` for a number): the field changes, the
    /// change applies, and `config.xml` is written through the door.
    pub fn click(&mut self, control: &Control, step: i64, cx: &mut Context<Self>) {
        let value = field(control, cx);
        let raw = preferences::clicked(control, &value, step);
        cx.global_mut::<Preferences>()
            .change(control.entry, control.attr, &raw);
        crate::preferences::apply(cx);
        crate::preferences::save(cx);
        cx.notify();
    }
}

fn field(control: &Control, cx: &App) -> String {
    cx.global::<Preferences>()
        .config
        .value(control.entry, control.attr)
        .unwrap_or_default()
        .to_owned()
}

impl EventEmitter<DismissEvent> for PreferencesDialog {}

impl Focusable for PreferencesDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for PreferencesDialog {}

impl Render for PreferencesDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = &PAGES[self.page];
        let list = PAGES.iter().enumerate().map(|(index, page)| {
            ListItem::new(("page", index))
                .toggle_state(index == self.page)
                .on_click(cx.listener(move |this, _, _, cx| this.select_page(index, cx)))
                .child(Label::new(page.title).size(LabelSize::Small))
        });
        let mut controls = v_flex().gap_1();
        for (index, control) in page.controls.iter().enumerate() {
            let value = field(control, cx);
            let set = preferences::is_set(control, &value);
            let element =
                match control.kind {
                    Kind::Check { .. } => Checkbox::new(("control", index), ToggleState::from(set))
                        .label(control.label)
                        .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                        .into_any_element(),
                    Kind::Radio { .. } => Button::new(("control", index), control.label)
                        .toggle_state(set)
                        .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                        .into_any_element(),
                    Kind::Number { .. } => h_flex()
                        .gap_1()
                        .child(Label::new(control.label).size(LabelSize::Small))
                        .child(Button::new(("less", index), "-").on_click(
                            cx.listener(move |this, _, _, cx| this.click(control, -1, cx)),
                        ))
                        .child(Label::new(value))
                        .child(Button::new(("more", index), "+").on_click(
                            cx.listener(move |this, _, _, cx| this.click(control, 1, cx)),
                        ))
                        .into_any_element(),
                };
            controls = controls.child(element);
        }
        let disabled = preferences::disabled(page)
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                div()
                    .id(("disabled", index))
                    .tooltip(Tooltip::text(row.tooltip))
                    .child(
                        Label::new(row.label)
                            .size(LabelSize::Small)
                            .color(Color::Disabled),
                    )
            });
        h_flex()
            .key_context("Preferences")
            .track_focus(&self.focus)
            .elevation_3(cx)
            .w(px(720.))
            .h(px(480.))
            .items_start()
            .child(
                v_flex()
                    .id("pages")
                    .w(px(190.))
                    .h_full()
                    .overflow_y_scroll()
                    .children(list),
            )
            .child(
                v_flex()
                    .id("page")
                    .flex_1()
                    .h_full()
                    .p_2()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(Label::new(page.title))
                    .child(controls)
                    .children(disabled),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui::TestAppContext;
    use npp_core::formats::{MAX_FILE_BYTES, config::Config};

    use super::*;
    use crate::highlight::tests::{command, file, menu, window_with};

    /// PREF-CTRL-1: Settings > Preferences... opens the dialog; a control changes `config.xml`
    /// through the door and Zed's setting at once.
    #[gpui::test]
    async fn preferences_command_opens_and_controls_write_config(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "x\n");
        let (window, workspace, _editor) = window_with(path, cx).await;
        menu(command("IDM_SETTING_PREFERENCE"), window, &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<PreferencesDialog>(cx)
            })
            .expect("the dialog opens");
        let indentation = PAGES
            .iter()
            .position(|page| page.title == "Indentation")
            .expect("page");
        let size = PAGES[indentation]
            .controls
            .iter()
            .find(|control| control.attr == Some("size"))
            .expect("size");
        dialog.update(cx, |dialog, cx| {
            dialog.select_page(indentation, cx);
            dialog.click(size, 1, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let tab = language::language_settings::all_language_settings(None, cx)
                .defaults
                .tab_size;
            assert_eq!(tab.get(), 5, "Zed's tab size follows");
            let root = cx
                .global::<crate::themes::Themes>()
                .root
                .as_ref()
                .expect("settings folder");
            let bytes = root
                .read(Path::new(crate::preferences::CONFIG), MAX_FILE_BYTES)
                .expect("config.xml written");
            let config = Config::parse(&bytes).expect("parses");
            assert_eq!(config.value("TabSetting", Some("size")), Some("5"));
        });
    }
}
