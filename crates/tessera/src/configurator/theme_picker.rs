use std::path::Path;

use gpui::{App, BorrowAppContext as _, Context, PromptLevel, Window};
use npp_core::{
    formats::{MAX_FILE_BYTES, stylers::StylersFile},
    theme::{Choice, DARK_THEME, DEFAULT_THEME, theme_name},
};
use ui::{ContextMenu, ContextMenuEntry, DropdownMenu, IconPosition, prelude::*};

use super::StyleConfigurator;
use crate::{
    localization,
    preferences::{self, Preferences},
    themes::{self, Refusal, Themes},
};

#[derive(Default)]
pub(super) struct ThemePicker {
    preview: Option<Preview>,
    switch_pending: bool,
}

struct Preview {
    name: Option<String>,
    file: StylersFile,
    needs_file: bool,
}

fn configured_theme(choice: &Choice, dark: bool) -> Option<&str> {
    if dark {
        Some(&choice.dark)
    } else {
        choice.light.as_deref()
    }
}

fn label(name: Option<&str>) -> String {
    name.map_or_else(
        || DEFAULT_THEME.to_owned(),
        |name| theme_name(Path::new(name)),
    )
}

/// The local catalogue (`WordStyleDlg.cpp:95–113`) and the shipped dark palette.
fn choices(themes: &Themes, dark: bool) -> Vec<(Option<String>, String)> {
    let directory = themes.folder.join("themes");
    let default = themes.folder.join("stylers.xml");
    let mut choices: Vec<_> = themes
        .list
        .iter()
        .filter_map(|entry| {
            if entry.path == default {
                return (!dark).then(|| (None, entry.name.clone()));
            }
            let name = entry.path.file_name()?.to_str()?;
            (entry.path.parent() == Some(directory.as_path())
                && name == name.trim()
                && !name.contains(['/', '\\', '\0'])
                && name != "."
                && name != ".."
                && (dark || !name.eq_ignore_ascii_case("stylers.xml"))
                && entry.path.extension()?.eq_ignore_ascii_case("xml"))
            .then(|| (Some(name.to_owned()), entry.name.clone()))
        })
        .collect();
    if !choices
        .iter()
        .any(|(name, _)| name.as_deref() == Some(DARK_THEME))
    {
        choices.push((Some(DARK_THEME.to_owned()), label(Some(DARK_THEME))));
    }
    choices
}

fn load(themes: &Themes, name: Option<String>) -> Result<Preview, Refusal> {
    let root = themes
        .root
        .as_ref()
        .ok_or_else(|| Refusal::NoFolder(themes.folder.clone()))?;
    let rel = name.as_deref().map_or_else(
        || Path::new("stylers.xml").to_owned(),
        |name| Path::new("themes").join(name),
    );
    let (file, needs_file) = match root.read(&rel, MAX_FILE_BYTES) {
        Ok(bytes) => (StylersFile::parse(&bytes).map_err(Refusal::Format)?, false),
        Err(error) if error.is_not_found() && name.as_deref() == Some(DARK_THEME) => {
            (themes::factory_styles(true).clone(), true)
        }
        Err(error) => return Err(error.into()),
    };
    Ok(Preview {
        name,
        file,
        needs_file,
    })
}

impl StyleConfigurator {
    pub(super) fn theme_changed(&self) -> bool {
        self.theme_picker.preview.is_some()
    }

    fn current_theme<'a>(&'a self, cx: &'a App) -> Option<&'a str> {
        if let Some(preview) = &self.theme_picker.preview {
            return preview.name.as_deref();
        }
        cx.try_global::<Themes>()
            .and_then(|themes| configured_theme(&themes.choice, self.session.dark))
    }

    pub(super) fn theme_selector(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DropdownMenu {
        let selected = self.current_theme(cx).map(str::to_owned);
        let text = label(selected.as_deref());
        let choices = cx
            .try_global::<Themes>()
            .map_or_else(Vec::new, |themes| choices(themes, self.session.dark));
        let disabled = choices.is_empty() || self.theme_picker.switch_pending;
        let this = cx.entity().downgrade();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            choices.into_iter().fold(menu, |menu, (name, label)| {
                let this = this.clone();
                menu.item(
                    ContextMenuEntry::new(label)
                        .toggleable(IconPosition::Start, name == selected)
                        .handler(move |window, cx| {
                            this.update(cx, |this, cx| {
                                this.request_theme(name.clone(), window, cx)
                            })
                            .ok();
                        }),
                )
            })
        });
        DropdownMenu::new("style-theme", text.clone(), menu)
            .aria_label("Select theme")
            .aria_value(text)
            .disabled(disabled)
    }

    fn request_theme(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_theme(cx);
        if self.theme_picker.switch_pending || current == name.as_deref() {
            return;
        }
        let themes = cx.global::<Themes>();
        let next = if configured_theme(&themes.choice, self.session.dark) == name.as_deref() {
            None
        } else {
            match load(themes, name) {
                Ok(preview) => Some(preview),
                Err(error) => {
                    theme_error(
                        "The selected theme could not be loaded.",
                        &error,
                        window,
                        cx,
                    );
                    return;
                }
            }
        };
        if !self.session.dirty {
            self.apply_theme_preview(next, window, cx);
            return;
        }

        // `switchToTheme` prompts before replacing the current styles (`WordStyleDlg.cpp:924–943`).
        let (title, detail) = localization::message(
            cx,
            "SwitchUnsavedThemeWarning",
            "$STR_REPLACE$",
            "Unsaved changes are about to be discarded!\nDo you want to save your changes before switching themes?",
            0,
            Some(&label(current)),
        );
        self.theme_picker.switch_pending = true;
        cx.notify();
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&detail),
            &["Save", "Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                if !std::mem::take(&mut this.theme_picker.switch_pending) {
                    return;
                }
                cx.notify();
                match answer {
                    Ok(0) => {
                        if let Err(error) = this.write_current_styles(cx) {
                            theme_error("The styles could not be saved.", &error, window, cx);
                            return;
                        }
                    }
                    Ok(1) => {}
                    _ => return,
                }
                this.apply_theme_preview(next, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn apply_theme_preview(
        &mut self,
        preview: Option<Preview>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.font_picker = None;
        self.color_picker = None;
        self.session.working = preview
            .as_ref()
            .map_or(&self.session.before, |preview| &preview.file.stylers)
            .clone();
        self.session.order = self
            .session
            .working
            .sorted_lexers()
            .filter_map(|sorted| {
                self.session
                    .working
                    .lexers
                    .iter()
                    .position(|lexer| std::ptr::eq(lexer, sorted))
            })
            .collect();
        self.session.lexer = 0;
        self.session.style = 0;
        self.session.dirty = false;
        self.theme_picker.preview = preview;
        let themes = cx.global_mut::<Themes>();
        if let Some(preview) = &self.theme_picker.preview {
            themes.set_style_preview(self.session.dark, preview.name.as_deref());
        } else {
            themes.clear_style_preview();
        }
        self.session.apply(cx);
        self.fill(window, cx);
        cx.notify();
    }

    fn write_current_styles(&mut self, cx: &mut App) -> anyhow::Result<()> {
        let themes = cx.global::<Themes>();
        let dark = self.session.dark;
        let mut choice = themes.choice.clone();
        let mut file = match &self.theme_picker.preview {
            Some(preview) => {
                set_choice(&mut choice, dark, preview.name.clone());
                preview.file.clone()
            }
            None => {
                let file = if dark {
                    &themes.files.dark
                } else {
                    &themes.files.light
                };
                let path = themes::save_path(themes, dark);
                file.clone().ok_or_else(|| {
                    anyhow::anyhow!(
                        "“{}” failed to load, so it is not saved over.",
                        path.display()
                    )
                })?
            }
        };
        let root = themes
            .root
            .as_ref()
            .ok_or_else(|| Refusal::NoFolder(themes.folder.clone()))?;
        file.stylers = self.session.working.clone();
        themes::save_styles(root, &choice, dark, &file.to_bytes())?;

        if let Some(preview) = &mut self.theme_picker.preview {
            preview.file = file;
            preview.needs_file = false;
        } else {
            set_file(cx.global_mut::<Themes>(), dark, file);
            self.session.before = self.session.working.clone();
        }
        self.session.dirty = false;
        Ok(())
    }

    pub(super) fn save_theme(&mut self, cx: &mut App) -> anyhow::Result<()> {
        let wrote_styles = self.session.dirty
            || self
                .theme_picker
                .preview
                .as_ref()
                .is_some_and(|preview| preview.needs_file);
        if wrote_styles {
            self.write_current_styles(cx)?;
        }
        if let Err(error) = self.write_style_preferences(cx) {
            return Err(if wrote_styles {
                error.context(
                    "The theme XML was saved. The theme selection or overrides are still pending.",
                )
            } else {
                error
            });
        }
        if let Some(Preview { name, file, .. }) = self.theme_picker.preview.take() {
            let dark = self.session.dark;
            let themes = cx.global_mut::<Themes>();
            set_choice(&mut themes.choice, dark, name);
            set_file(themes, dark, file);
            themes.clear_style_preview();
        }
        Ok(())
    }

    fn write_style_preferences(&self, cx: &mut App) -> anyhow::Result<()> {
        let theme = self.theme_picker.preview.as_ref().map(|preview| {
            (
                theme_attribute(self.session.dark),
                preview.name.as_deref().unwrap_or_default(),
            )
        });
        if theme.is_none() && !cx.global::<Preferences>().style_override_pending() {
            return Ok(());
        }
        cx.update_global::<Preferences, _>(|preferences, cx| {
            let themes = cx.global::<Themes>();
            let root = themes
                .root
                .as_ref()
                .ok_or_else(|| Refusal::NoFolder(themes.folder.clone()))?;
            preferences
                .commit_style_preview(root, theme)
                .map_err(|error| {
                    anyhow::anyhow!(
                        "The style preferences could not be saved in config.xml: {error}"
                    )
                })
        })
    }

    pub(super) fn restore_theme(&mut self, cx: &mut App) {
        self.theme_picker.switch_pending = false;
        cx.global_mut::<Themes>().clear_style_preview();
        let restored_overrides = cx.global_mut::<Preferences>().cancel_style_preview();
        self.session.dirty |= self.theme_picker.preview.take().is_some();
        self.session.restore(cx);
        if restored_overrides {
            preferences::apply(cx);
        }
    }
}

fn theme_attribute(dark: bool) -> &'static str {
    if dark {
        "darkThemeName"
    } else {
        "lightThemeName"
    }
}

fn set_choice(choice: &mut Choice, dark: bool, name: Option<String>) {
    if dark {
        choice.dark = name.unwrap_or_else(|| DARK_THEME.to_owned());
    } else {
        choice.light = name;
    }
}

fn set_file(themes: &mut Themes, dark: bool, file: StylersFile) {
    if dark {
        themes.files.dark = Some(file);
    } else {
        themes.files.light = Some(file);
    }
}

fn theme_error(title: &str, error: &dyn std::fmt::Display, window: &mut Window, cx: &mut App) {
    let answer = window.prompt(
        PromptLevel::Critical,
        title,
        Some(&error.to_string()),
        &["OK"],
        cx,
    );
    cx.background_spawn(answer).detach();
}

#[cfg(test)]
mod tests {
    use crate::highlight;
    use gpui::TestAppContext;
    use npp_core::formats::stylers::Colour;

    use super::*;
    use crate::highlight::tests::{command, file, menu, window_with};

    #[gpui::test]
    async fn dirty_theme_switch_keeps_edits_until_the_user_answers(cx: &mut TestAppContext) {
        let (_folder, path) = file("sample.txt", "sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        cx.update(|cx| {
            let preferences = cx.global_mut::<Preferences>();
            preferences.change("DarkMode", Some("enableWindowsMode"), "no");
            crate::preferences::apply(cx);
        });
        menu(command("IDM_LANGSTYLE_CONFIG_DLG"), window, &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<StyleConfigurator>(cx)
            })
            .expect("style configurator");
        let xml = cx.update(|cx| themes::save_path(cx.global::<Themes>(), false));
        let seeded = std::fs::read(&xml).expect("seeded styles file");
        let edited = Colour::from_attribute("123456");
        dialog.update(cx, |dialog, cx| {
            assert!(dialog.session.edit(|style| style.fg = edited));
            dialog.session.apply(cx);
        });
        let select = |name: Option<&str>, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    dialog.update(cx, |dialog, cx| {
                        dialog.request_theme(name.map(str::to_owned), window, cx)
                    });
                })
                .expect("window");
            cx.run_until_parked();
        };

        select(Some(DARK_THEME), cx);
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(dialog.read_with(cx, |dialog, cx| {
            dialog.current_theme(cx).is_none() && dialog.session.dirty
        }));
        assert_eq!(std::fs::read(&xml).expect("styles file"), seeded);

        select(Some(DARK_THEME), cx);
        cx.simulate_prompt_answer("Save");
        cx.run_until_parked();
        let written = std::fs::read(&xml).expect("saved styles file");
        let saved = StylersFile::parse(&written).expect("saved styles parse");
        assert_eq!(saved.stylers.widgets[0].fg, edited);
        assert!(dialog.read_with(cx, |dialog, cx| {
            dialog.current_theme(cx) == Some(DARK_THEME)
                && cx.global::<Themes>().choice.light.is_none()
                && !dialog.session.dirty
        }));

        dialog.update(cx, |dialog, cx| {
            assert!(dialog.session.edit(|style| style.fg = edited));
            dialog.session.apply(cx);
        });
        select(None, cx);
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(dialog.read_with(cx, |dialog, cx| {
            dialog.current_theme(cx).is_none() && !dialog.session.dirty
        }));
        assert_eq!(std::fs::read(&xml).expect("styles file"), written);
        let dark_path = xml.with_file_name("themes").join(DARK_THEME);
        assert!(!dark_path.exists(), "discard did not write the preview");

        select(Some(DARK_THEME), cx);
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| workspace.hide_modal(window, cx));
            })
            .expect("window");
        cx.run_until_parked();
        assert!(cx.update(|cx| highlight::current(cx).0.light == saved.stylers));
    }
}
