//! Settings > Preferences... (`IDM_SETTING_PREFERENCE`, `NppCommands.cpp:3509-3519`; chapter
//! `docs/spec/08-preferences.md`): Notepad++'s page list, the controls Tessera performs, and the
//! other fields of each page shown disabled with the reason. Each change is written to
//! `config.xml` through the settings door and applied at once, as Notepad++'s sub-dialogs apply
//! each control when it changes (`preferenceDlg.cpp`). Every string is the localization file's
//! (`changePrefereceDlgLang`), English when none is loaded (L10N-DLG-1).

use editor::{Editor, EditorEvent};
use gpui::{App, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Render, Subscription};
use npp_core::preferences::{self, Control, Kind, PAGES, Row};
use ui::{Button, Checkbox, Label, LabelSize, ListItem, ToggleState, Tooltip, prelude::*};
use workspace::{ModalView, Workspace};

use crate::localization::{self, Localization};
use crate::preferences::Preferences;

pub struct PreferencesDialog {
    focus: FocusHandle,
    page: usize,
    /// Each text box control and its field, which writes the control's field as it changes.
    fields: Vec<(&'static Control, Entity<Editor>)>,
    _subscriptions: Vec<Subscription>,
}

impl PreferencesDialog {
    /// `IDM_SETTING_PREFERENCE`: `doDialog` shows the one dialog.
    pub fn show(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        Self::show_page(workspace, None, window, cx);
    }

    /// The dialog at the page whose nativeLang key is `key` (`showDialogByName`), as
    /// Edit > On Selection > Change Search Engine... opens it (`NppCommands.cpp:888-893`).
    pub fn show_page(
        workspace: &mut Workspace,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let page = key
            .and_then(|key| PAGES.iter().position(|page| page.key == key))
            .unwrap_or(0);
        // `SearchEngineSubDlg`'s WM_INITDIALOG settles the choice (`preferenceDlg.cpp:7138-7149`).
        let config = &cx.global::<Preferences>().config;
        let settled = preferences::search_engine_on_open(
            config
                .value("searchEngine", Some("searchEngineChoice"))
                .unwrap_or_default(),
            config
                .value("searchEngine", Some("searchEngineCustom"))
                .unwrap_or_default(),
        );
        if let Some(choice) = settled {
            cx.global_mut::<Preferences>().change(
                "searchEngine",
                Some("searchEngineChoice"),
                choice,
            );
        }
        workspace.toggle_modal(window, cx, |window, cx| {
            let mut fields = Vec::new();
            let mut subscriptions = Vec::new();
            for control in PAGES.iter().flat_map(|page| page.controls) {
                if !matches!(control.kind, Kind::Text { .. } | Kind::Char) {
                    continue;
                }
                let value = preferences::shown(control, &field(control, cx));
                let editor = crate::dialog::field(&value, window, cx);
                subscriptions.push(cx.subscribe(
                    &editor,
                    move |this: &mut Self, editor, event: &EditorEvent, cx| {
                        if matches!(event, EditorEvent::BufferEdited) {
                            let text = crate::dialog::text(&editor, cx);
                            this.type_text(control, &text, cx);
                        }
                    },
                ));
                fields.push((control, editor));
            }
            PreferencesDialog {
                focus: cx.focus_handle(),
                page,
                fields,
                _subscriptions: subscriptions,
            }
        });
    }

    /// Text typed into `control`'s box: the field changes and `config.xml` is written through
    /// the door, as `EN_CHANGE` sets it.
    pub fn type_text(&mut self, control: &Control, text: &str, cx: &mut Context<Self>) {
        let raw = preferences::typed(control, text);
        if field(control, cx) == raw {
            return;
        }
        cx.global_mut::<Preferences>()
            .change(control.entry, control.attr, &raw);
        crate::preferences::save(cx);
        cx.notify();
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

    /// General > Localization: the language switches at once (L10N-SWITCH-1).
    pub fn pick_language(&mut self, language: &'static str, cx: &mut Context<Self>) {
        if let Err(error) = localization::switch(language, cx) {
            log::error!("{error}");
        }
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
        let localization = cx.global::<Localization>();
        let strings = localization.strings();
        let title = |page: &preferences::Page| {
            strings
                .page(page.key)
                .and_then(|p| p.title.as_deref())
                .map(npp_core::formats::native_lang::plain)
                .unwrap_or_else(|| page.title.to_owned())
        };
        let items = strings
            .page(page.key)
            .map(|p| p.items.clone())
            .unwrap_or_default();
        let page_title = title(page);
        let list: Vec<_> = PAGES
            .iter()
            .enumerate()
            .map(|(index, page)| {
                ListItem::new(("page", index))
                    .toggle_state(index == self.page)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_page(index, cx)))
                    .child(Label::new(title(page)).size(LabelSize::Small))
            })
            .collect();
        let mut controls = v_flex().gap_1();
        if page.key == "Global" {
            let current = localization.language();
            let heading = items
                .iter()
                .find(|(id, _)| *id == preferences::LOCALIZATION)
                .map(|(_, name)| npp_core::formats::native_lang::plain(name))
                .unwrap_or_else(|| "Localization".to_owned());
            controls = controls.child(Label::new(heading).size(LabelSize::Small));
            for (index, language) in localization::languages().enumerate() {
                controls = controls.child(
                    Button::new(("language", index), language)
                        .toggle_state(language == current)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.pick_language(language, cx)),
                        ),
                );
            }
        }
        for (index, control) in page.controls.iter().enumerate() {
            let value = field(control, cx);
            let set = preferences::is_set(control, &value);
            let label = preferences::label(control, &items);
            let element = match control.kind {
                Kind::Check { .. } => Checkbox::new(("control", index), ToggleState::from(set))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                    .into_any_element(),
                Kind::Radio { .. } | Kind::Custom { .. } => Button::new(("control", index), label)
                    .toggle_state(set)
                    .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                    .into_any_element(),
                Kind::Number { .. } => {
                    h_flex()
                        .gap_1()
                        .child(Label::new(label).size(LabelSize::Small))
                        .child(Button::new(("less", index), "-").on_click(
                            cx.listener(move |this, _, _, cx| this.click(control, -1, cx)),
                        ))
                        .child(Label::new(value))
                        .child(Button::new(("more", index), "+").on_click(
                            cx.listener(move |this, _, _, cx| this.click(control, 1, cx)),
                        ))
                        .into_any_element()
                }
                Kind::Text { .. } | Kind::Char => {
                    let input = match self.fields.iter().find(|(c, _)| std::ptr::eq(*c, control)) {
                        Some((_, editor)) => crate::dialog::boxed(editor, cx).into_any_element(),
                        None => Label::new(value).into_any_element(),
                    };
                    if label.is_empty() {
                        input
                    } else {
                        h_flex()
                            .gap_1()
                            .child(Label::new(label).size(LabelSize::Small))
                            .child(input)
                            .into_any_element()
                    }
                }
            };
            controls = controls.child(element);
        }
        let disabled =
            preferences::rows(page, &items)
                .into_iter()
                .enumerate()
                .map(|(index, row)| match row {
                    Row::Heading(label) => div()
                        .id(("disabled", index))
                        .pt_1()
                        .child(Label::new(label).size(LabelSize::Small).color(Color::Muted)),
                    Row::Disabled { label, tooltip } => div()
                        .id(("disabled", index))
                        .tooltip(Tooltip::text(tooltip))
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(Color::Disabled),
                        ),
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
                    .child(Label::new(page_title))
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

    fn menu_names(cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            cx.get_menus()
                .expect("menus set")
                .iter()
                .map(|menu| menu.name.to_string())
                .collect()
        })
    }

    /// L10N-SWITCH-1: General > Localization switches the menus and the dialog at once, and
    /// writes the chosen file over `nativeLang.xml` through the door; English restores the
    /// resource labels.
    #[gpui::test]
    async fn localization_switches_menus_at_once(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "x\n");
        let (window, workspace, _editor) = window_with(path, cx).await;
        cx.update(crate::menus::refresh);
        cx.run_until_parked();
        assert!(menu_names(cx).contains(&"File".to_owned()));
        menu(command("IDM_SETTING_PREFERENCE"), window, &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<PreferencesDialog>(cx)
            })
            .expect("the dialog opens");
        dialog.update(cx, |dialog, cx| dialog.pick_language("Français", cx));
        cx.run_until_parked();
        let names = menu_names(cx);
        assert!(names.contains(&"Fichier".to_owned()), "{names:?}");
        assert!(!names.iter().any(|name| name.contains('&')), "{names:?}");
        cx.update(|cx| {
            let localization = cx.global::<Localization>();
            assert_eq!(localization.language(), "Français");
            let root = cx
                .global::<crate::themes::Themes>()
                .root
                .as_ref()
                .expect("settings folder");
            let bytes = root
                .read(Path::new(localization::NATIVE_LANG), MAX_FILE_BYTES)
                .expect("nativeLang.xml written");
            assert_eq!(bytes, localization::shipped("french.xml").expect("french"));
        });
        dialog.update(cx, |dialog, cx| dialog.pick_language("English", cx));
        cx.run_until_parked();
        assert!(menu_names(cx).contains(&"File".to_owned()));
    }
}
