//! Settings > Preferences... (`IDM_SETTING_PREFERENCE`, `NppCommands.cpp:3509-3519`; chapter
//! `docs/spec/08-preferences.md`): Notepad++'s page list, the controls Tessera performs, and the
//! other fields of each page shown disabled with the reason. Each change is written to
//! `config.xml` through the settings door and applied at once, as Notepad++'s sub-dialogs apply
//! each control when it changes (`preferenceDlg.cpp`). Every string is the localization file's
//! (`changePrefereceDlgLang`), English when none is loaded (L10N-DLG-1).

use editor::{Editor, EditorEvent};
use gpui::{App, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Render, Subscription};
use npp_core::{
    preferences::{self, Control, Kind, PAGES, Row},
    theme::{Appearance, Choice},
};
use ui::{Button, Checkbox, Label, LabelSize, ListItem, ToggleState, Tooltip, prelude::*};
use workspace::{ModalView, Workspace};

use crate::localization::{self, Localization};
use crate::preferences::Preferences;

/// The page after Notepad++'s: the settings Notepad++ does not have (MAC-PREF-1).
pub const TESSERA_PAGE: usize = PAGES.len();

/// Its title in the page list.
const TESSERA_TITLE: &str = "Tessera";
const SEARCH_LABEL: &str = "Search preferences";

pub struct PreferencesDialog {
    focus: FocusHandle,
    page: usize,
    target: Option<(u32, FocusHandle)>,
    search: Entity<Editor>,
    rescue_days: Entity<Editor>,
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
        workspace.toggle_modal(window, cx, |window, cx| Self::new(key, None, window, cx));
    }

    pub(crate) fn new(
        key: Option<&str>,
        target: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
        let search = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text(SEARCH_LABEL, window, cx);
            editor
        });
        let mut fields = Vec::new();
        let mut subscriptions = vec![cx.subscribe(&search, |_, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                cx.notify();
            }
        })];
        let retention = crate::tessera_defaults::RESCUED_DOCUMENTS_DAYS;
        let rescue_days = crate::dialog::field(&retention.get(cx).to_string(), window, cx);
        subscriptions.push(
            cx.subscribe(&rescue_days, |_, editor, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited)
                    && let Ok(days) = crate::dialog::text(&editor, cx).trim().parse()
                {
                    crate::tessera_defaults::RESCUED_DOCUMENTS_DAYS.set(days, cx);
                    cx.notify();
                }
            }),
        );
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
        let target = target
            .filter(|&id| PAGES[page].controls.iter().any(|control| control.id == id))
            .map(|id| (id, cx.focus_handle()));
        PreferencesDialog {
            focus: cx.focus_handle(),
            page,
            target,
            search,
            rescue_days,
            fields,
            _subscriptions: subscriptions,
        }
    }

    /// Text typed into `control`'s box: the field changes and `config.xml` is written through
    /// the door, as `EN_CHANGE` sets it.
    pub fn type_text(&mut self, control: &Control, text: &str, cx: &mut Context<Self>) {
        let raw = preferences::typed(control, text);
        if field(control, cx) == raw {
            return;
        }
        let (entry, attr) = control.field(crate::themes::is_dark(cx));
        cx.global_mut::<Preferences>().change(entry, attr, &raw);
        crate::preferences::apply(cx);
        crate::preferences::save(cx);
        cx.notify();
    }

    /// Notepad++'s pages, then Tessera's own ([`TESSERA_PAGE`]).
    pub fn select_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let page = page.min(TESSERA_PAGE);
        if self.page != page {
            self.target = None;
            self.page = page;
        }
        cx.notify();
    }

    /// The Tessera page's "Index recent files in Spotlight" (MAC-SPOT-1): a `UserDefaults`
    /// setting, never written to a Notepad++ file (MAC-PREF-1).
    pub fn toggle_spotlight(&mut self, cx: &mut Context<Self>) {
        let on = !crate::spotlight::enabled(cx);
        crate::spotlight::set_enabled(on, cx);
        cx.notify();
    }

    /// A click on `control` of the current page (`step` for a number): the field changes, the
    /// change applies, and `config.xml` is written through the door.
    pub fn click(&mut self, control: &Control, step: i64, cx: &mut Context<Self>) {
        let value = field(control, cx);
        let raw = preferences::clicked(control, &value, step);
        let (entry, attr) = control.field(crate::themes::is_dark(cx));
        cx.global_mut::<Preferences>().change(entry, attr, &raw);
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

    fn pick_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        let system_dark = theme::SystemAppearance::global(cx).0 == theme::Appearance::Dark;
        let settings = cx.global_mut::<Preferences>();
        for (attr, enabled) in [
            ("enable", appearance.is_dark(system_dark)),
            ("enableWindowsMode", appearance == Appearance::System),
        ] {
            settings.change("DarkMode", Some(attr), if enabled { "yes" } else { "no" });
        }
        crate::preferences::apply(cx);
        crate::preferences::save(cx);
        cx.notify();
    }
}

fn field(control: &Control, cx: &App) -> String {
    let (entry, attr) = control.field(crate::themes::is_dark(cx));
    cx.global::<Preferences>()
        .config
        .value(entry, attr)
        .unwrap_or_default()
        .to_owned()
}

fn localized_label(items: &[(u32, String)], id: u32, fallback: &str) -> String {
    items
        .iter()
        .find(|(item, _)| *item == id)
        .map(|(_, label)| npp_core::formats::native_lang::plain(label))
        .unwrap_or_else(|| fallback.to_owned())
}

fn appearance_label(
    items: &[(u32, String)],
    id: u32,
    fallback: &str,
    appearance: Appearance,
) -> String {
    if appearance == Appearance::System {
        fallback.to_owned()
    } else {
        localized_label(items, id, fallback)
    }
}

impl EventEmitter<DismissEvent> for PreferencesDialog {}

impl Focusable for PreferencesDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.target
            .as_ref()
            .map_or(&self.focus, |(_, focus)| focus)
            .clone()
    }
}

impl ModalView for PreferencesDialog {}

impl Render for PreferencesDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = self.visible_pages(cx);
        let shown = pages
            .iter()
            .find(|(index, _)| *index == self.page)
            .or_else(|| pages.first());
        let Some((index, title)) = shown else {
            let body = v_flex()
                .debug_selector(|| "PREFERENCES-NO-MATCH".into())
                .child(Label::new("No matching settings"));
            return self.frame(body, &pages, None, window, cx);
        };
        let index = *index;
        let body = v_flex()
            .gap_2()
            .debug_selector(move || format!("PREFERENCES-CONTROLS-{}", page_key(index)))
            .child(Label::new(title.clone()));
        if index == TESSERA_PAGE {
            let controls = v_flex()
                .gap_1()
                .child(
                    Checkbox::new(
                        "spotlight",
                        ToggleState::from(crate::spotlight::enabled(cx)),
                    )
                    .label(crate::spotlight::LABEL)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_spotlight(cx))),
                )
                .children(
                    crate::tessera_defaults::BOOLEAN_SETTINGS
                        .iter()
                        .map(|&setting| {
                            Checkbox::new(setting.key, ToggleState::from(setting.get(cx)))
                                .label(setting.label)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let next = !setting.get(cx);
                                    setting.set(next, cx);
                                    if setting.key
                                        == crate::tessera_defaults::SPELL_CHECK_AS_YOU_TYPE.key
                                    {
                                        crate::tessera_tools::repaint_all_editors(cx);
                                    } else if setting.key
                                        == crate::tessera_defaults::HONOR_EDITORCONFIG_INDENT.key
                                        && !next
                                    {
                                        crate::tessera_tools::clear_editorconfig_overrides(cx);
                                    }
                                    cx.notify();
                                }))
                        }),
                );
            let retention = h_flex()
                .gap_1()
                .child(Label::new(
                    crate::tessera_defaults::RESCUED_DOCUMENTS_DAYS.label,
                ))
                .child(crate::dialog::boxed(&self.rescue_days, cx));
            return self.frame(
                body.child(controls.child(retention)),
                &pages,
                Some(index),
                window,
                cx,
            );
        }
        let page = &PAGES[index];
        let localization = cx.global::<Localization>();
        let strings = localization.strings();
        let items = strings
            .page(page.key)
            .map(|p| p.items.clone())
            .unwrap_or_default();
        let mut controls = v_flex().gap_1();
        if page.key == "Global" {
            let current = localization.language();
            let heading = localized_label(&items, preferences::LOCALIZATION, "Localization");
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
        if page.key == "DarkMode" {
            let current = Choice::from_config(&cx.global::<Preferences>().config).appearance;
            controls = controls.child(h_flex().gap_1().flex_wrap().children(
                preferences::APPEARANCE_CHOICES.map(|(id, fallback, appearance)| {
                    let title = appearance_label(&items, id, fallback, appearance);
                    div()
                        .debug_selector(move || format!("PREFERENCE-APPEARANCE-{id}"))
                        .child(
                            Button::new(("appearance", id as usize), title)
                                .toggle_state(appearance == current)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pick_appearance(appearance, cx);
                                })),
                        )
                }),
            ));
        }
        let target = (index == self.page)
            .then_some(self.target.as_ref())
            .flatten();
        for (control_index, control) in page.controls.iter().enumerate() {
            let value = field(control, cx);
            let set = preferences::is_set(control, &value);
            let label = preferences::label(control, &items);
            let element = match control.kind {
                Kind::Check { .. } | Kind::Bit { .. } => {
                    Checkbox::new(("control", control_index), ToggleState::from(set))
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                        .into_any_element()
                }
                Kind::UrlOption { .. } => {
                    let disabled = value.trim() == "0";
                    let box_el = Checkbox::new(("control", control_index), ToggleState::from(set))
                        .label(label)
                        .disabled(disabled);
                    if disabled {
                        box_el.into_any_element()
                    } else {
                        box_el
                            .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                            .into_any_element()
                    }
                }
                Kind::Radio { .. } | Kind::Custom { .. } => {
                    Button::new(("control", control_index), label)
                        .toggle_state(set)
                        .on_click(cx.listener(move |this, _, _, cx| this.click(control, 0, cx)))
                        .into_any_element()
                }
                Kind::Number { .. } => {
                    h_flex()
                        .gap_1()
                        .child(Label::new(label).size(LabelSize::Small))
                        .child(Button::new(("less", control_index), "-").on_click(
                            cx.listener(move |this, _, _, cx| this.click(control, -1, cx)),
                        ))
                        .child(Label::new(preferences::shown(control, &value)))
                        .child(Button::new(("more", control_index), "+").on_click(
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
            let element = match target {
                Some((id, focus)) if *id == control.id => div()
                    .id(("linked-setting", *id as usize))
                    .track_focus(focus)
                    .border_1()
                    .border_color(cx.theme().colors().border_focused)
                    .rounded_sm()
                    .px_1()
                    .on_action(cx.listener(move |this, _: &menu::Confirm, _, cx| {
                        this.click(control, 0, cx);
                    }))
                    .child(element)
                    .into_any_element(),
                _ => element,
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
        self.frame(
            body.child(controls).children(disabled),
            &pages,
            Some(index),
            window,
            cx,
        )
    }
}

fn page_key(index: usize) -> &'static str {
    PAGES.get(index).map_or(TESSERA_TITLE, |page| page.key)
}

impl PreferencesDialog {
    fn visible_pages(&self, cx: &App) -> Vec<(usize, String)> {
        let query = crate::dialog::text(&self.search, cx).trim().to_lowercase();
        let matches = |label: &str| label.to_lowercase().contains(&query);
        let strings = cx.global::<Localization>().strings();
        PAGES
            .iter()
            .enumerate()
            .filter_map(|(index, page)| {
                let localized = strings.page(page.key);
                let items = localized.map_or(&[][..], |p| p.items.as_slice());
                if !query.is_empty() {
                    let special_controls = || match page.key {
                        "Global" => {
                            matches(&localized_label(
                                items,
                                preferences::LOCALIZATION,
                                "Localization",
                            )) || localization::languages().any(matches)
                        }
                        "DarkMode" => preferences::APPEARANCE_CHOICES.into_iter().any(
                            |(id, fallback, appearance)| {
                                matches(&appearance_label(items, id, fallback, appearance))
                            },
                        ),
                        _ => false,
                    };
                    if !page
                        .controls
                        .iter()
                        .any(|control| matches(&preferences::label(control, items)))
                        && !special_controls()
                        && !preferences::rows(page, items)
                            .into_iter()
                            .any(|row| match row {
                                Row::Heading(label) | Row::Disabled { label, .. } => {
                                    matches(&label)
                                }
                            })
                    {
                        return None;
                    }
                }
                let title = localized
                    .and_then(|p| p.title.as_deref())
                    .map(npp_core::formats::native_lang::plain)
                    .unwrap_or_else(|| page.title.to_owned());
                Some((index, title))
            })
            .chain(
                (matches(crate::spotlight::LABEL)
                    || matches(crate::tessera_defaults::RESCUED_DOCUMENTS_DAYS.label)
                    || crate::tessera_defaults::BOOLEAN_SETTINGS
                        .iter()
                        .any(|setting| matches(setting.label)))
                .then(|| (TESSERA_PAGE, TESSERA_TITLE.to_owned())),
            )
            .collect()
    }

    /// The page list beside the page: its title, its controls, then its disabled rows.
    fn frame(
        &self,
        body: gpui::Div,
        pages: &[(usize, String)],
        active: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let list: Vec<_> = pages
            .iter()
            .map(|(index, title)| {
                let index = *index;
                div()
                    .flex_none()
                    .debug_selector(move || format!("PREFERENCES-PAGE-{}", page_key(index)))
                    .child(
                        ListItem::new(("page", index))
                            .aria_role(gpui::accesskit::Role::Button)
                            .aria_label(title.clone())
                            .toggle_state(active == Some(index))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_page(index, cx);
                                window.focus(&this.focus, cx);
                            }))
                            .child(Label::new(title.clone()).size(LabelSize::Small)),
                    )
            })
            .collect();
        let border = cx.theme().colors().border;
        let surface = cx.theme().colors().surface_background;
        crate::dialog::panel_frame(
            "Preferences",
            "Preferences",
            gpui::size(px(720.), px(480.)),
            window,
            cx,
        )
        .id("preferences")
        .track_focus(&self.focus)
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .child(
            crate::dialog::boxed(&self.search, cx)
                .id("preferences-search")
                .aria_label(SEARCH_LABEL)
                .debug_selector(|| "PREFERENCES-SEARCH".into()),
        )
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .flex_1()
                .min_h_0()
                .child(
                    v_flex()
                        .id("pages")
                        .w(gpui::relative(0.27))
                        .h_full()
                        .flex_none()
                        .overflow_y_scroll()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .bg(surface)
                        .children(list),
                )
                .child(
                    v_flex()
                        .id("page")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .child(body.flex_none()),
                ),
        )
        .child(
            h_flex()
                .flex_none()
                .justify_end()
                .pt_2()
                .border_t_1()
                .border_color(border)
                .child(
                    Button::new("done", "Done")
                        .style(ui::ButtonStyle::Filled)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                ),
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

    #[gpui::test]
    async fn preferences_search_filters_localized_controls_without_changing_settings(
        cx: &mut TestAppContext,
    ) {
        let (_folder, path) = file("example.txt", "sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        cx.update(crate::keymap::load);
        cx.update(|cx| localization::switch("Français", cx))
            .expect("the test settings folder accepts French");
        menu(command("IDM_SETTING_PREFERENCE"), window, &workspace, cx);

        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let config_before = visual.read(|cx| cx.global::<Preferences>().config.to_bytes());
        let bounds = |cx: &mut gpui::VisualTestContext, selector| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds(selector)
        };
        let search = bounds(&mut visual, "PREFERENCES-SEARCH").expect("search field");
        assert!(bounds(&mut visual, "PREFERENCES-CONTROLS-Global").is_some());
        visual.simulate_click(search.center(), gpui::Modifiers::none());
        visual.simulate_input("  NOM DU FICHIER DANS LA BARRE DE TITRE  ");
        assert!(bounds(&mut visual, "PREFERENCES-PAGE-MISC").is_some());
        assert!(bounds(&mut visual, "PREFERENCES-PAGE-Global").is_none());
        assert!(bounds(&mut visual, "PREFERENCES-CONTROLS-MISC").is_some());

        visual.simulate_keystrokes("cmd-a backspace");
        assert!(
            bounds(&mut visual, "PREFERENCES-CONTROLS-Global").is_some(),
            "clearing the search restores the original page"
        );
        visual.simulate_input("spotlight");
        assert!(bounds(&mut visual, "PREFERENCES-PAGE-Tessera").is_some());
        assert!(bounds(&mut visual, "PREFERENCES-CONTROLS-Tessera").is_some());

        visual.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                "not a preference label ".repeat(512),
            ));
        });
        visual.simulate_keystrokes("cmd-a cmd-v");
        assert!(bounds(&mut visual, "PREFERENCES-NO-MATCH").is_some());
        assert!(bounds(&mut visual, "PREFERENCES-CONTROLS-Tessera").is_none());
        assert_eq!(
            visual.read(|cx| cx.global::<Preferences>().config.to_bytes()),
            config_before
        );
    }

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

    #[gpui::test]
    async fn preferences_appearance_choices_apply_and_persist(cx: &mut TestAppContext) {
        use npp_core::theme::{Appearance, Choice};

        let (_folder, path) = file("example.txt", "sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        menu(command("IDM_SETTING_PREFERENCE"), window, &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<PreferencesDialog>(cx)
            })
            .expect("the dialog opens");
        let page = PAGES
            .iter()
            .position(|page| page.key == "DarkMode")
            .expect("Dark Mode");
        dialog.update(cx, |dialog, cx| dialog.select_page(page, cx));
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        for (selector, appearance) in [
            ("PREFERENCE-APPEARANCE-7132", Appearance::Dark),
            ("PREFERENCE-APPEARANCE-7133", Appearance::System),
            ("PREFERENCE-APPEARANCE-7131", Appearance::Light),
        ] {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = cx.debug_bounds(selector).expect("appearance control");
            cx.simulate_click(bounds.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            cx.read(|cx| {
                let dark = match appearance {
                    Appearance::Light => false,
                    Appearance::Dark => true,
                    Appearance::System => {
                        theme::SystemAppearance::global(cx).0 == theme::Appearance::Dark
                    }
                };
                assert_eq!(crate::themes::is_dark(cx), dark);
                let root = cx
                    .global::<crate::themes::Themes>()
                    .root
                    .as_ref()
                    .expect("settings folder");
                let bytes = root
                    .read(Path::new(crate::preferences::CONFIG), MAX_FILE_BYTES)
                    .expect("config.xml written");
                let config = Config::parse(&bytes).expect("parses");
                assert_eq!(Choice::from_config(&config).appearance, appearance);
            });
        }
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

    #[gpui::test]
    async fn newly_wired_controls_persist_and_apply_live(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "alpha beta alpha\n");
        let (window, workspace, _editor) = window_with(path, cx).await;
        menu(command("IDM_SETTING_PREFERENCE"), window, &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<PreferencesDialog>(cx)
            })
            .expect("the dialog opens");

        // Performance: toggle Large File Restriction off.
        let perf_idx = PAGES
            .iter()
            .position(|page| page.key == "Performance")
            .expect("Performance");
        let large_enabled = PAGES[perf_idx]
            .controls
            .iter()
            .find(|c| c.id == 7143)
            .expect("7143");
        dialog.update(cx, |dialog, cx| {
            dialog.select_page(perf_idx, cx);
            dialog.click(large_enabled, 0, cx);
        });

        // Margins/Border/Edge: toggle Change History "Show in the margin" bit (1 -> 0).
        let mbe_idx = PAGES
            .iter()
            .position(|page| page.key == "MarginsBorderEdge")
            .expect("MarginsBorderEdge");
        let ch_margin = PAGES[mbe_idx]
            .controls
            .iter()
            .find(|c| c.id == 6223)
            .expect("6223");
        dialog.update(cx, |dialog, cx| {
            dialog.select_page(mbe_idx, cx);
            dialog.click(ch_margin, 0, cx);
        });

        // Backup: snapshotBackupTiming displays seconds and stores ms (+1s: 7000 -> 8000).
        let backup_idx = PAGES
            .iter()
            .position(|page| page.key == "Backup")
            .expect("Backup");
        let timing = PAGES[backup_idx]
            .controls
            .iter()
            .find(|c| c.id == 6819)
            .expect("6819");
        assert_eq!(preferences::shown(timing, "7000"), "7");
        dialog.update(cx, |dialog, cx| {
            dialog.select_page(backup_idx, cx);
            dialog.click(timing, 1, cx);
        });

        // Cloud & Link: type custom URI schemes and verify live apply + config.xml write.
        let cloud_idx = PAGES
            .iter()
            .position(|page| page.key == "Cloud")
            .expect("Cloud");
        let schemes = PAGES[cloud_idx]
            .controls
            .iter()
            .find(|c| c.entry == "uriCustomizedSchemes")
            .expect("uriCustomizedSchemes");
        dialog.update(cx, |dialog, cx| {
            dialog.select_page(cloud_idx, cx);
            dialog.type_text(schemes, "https:// tessera://", cx);
        });

        cx.run_until_parked();
        cx.update(|cx| {
            let root = cx
                .global::<crate::themes::Themes>()
                .root
                .as_ref()
                .expect("settings folder");
            let bytes = root
                .read(Path::new(crate::preferences::CONFIG), MAX_FILE_BYTES)
                .expect("config.xml written");
            let config = Config::parse(&bytes).expect("parses");
            assert_eq!(
                config.value("largeFileRestriction", Some("isEnabled")),
                Some("no")
            );
            assert_eq!(
                config.value("ScintillaPrimaryView", Some("isChangeHistoryEnabled")),
                Some("0")
            );
            assert_eq!(
                config.value("Backup", Some("snapshotBackupTiming")),
                Some("8000")
            );
            assert_eq!(
                config.value("uriCustomizedSchemes", None),
                Some("https:// tessera://")
            );
        });
    }
}
