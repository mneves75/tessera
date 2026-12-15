use gpui::{Context, DismissEvent, Entity, Focusable, Subscription, Window};
use ui::{Button, ButtonStyle, prelude::*};

use super::StyleConfigurator;
use crate::preferences_dialog::PreferencesDialog;

pub(super) struct PreferencesLink {
    dialog: Entity<PreferencesDialog>,
    _dismissed: Subscription,
}

/// `goToPreferencesSettings` (`WordStyleDlg.cpp:1056–1181`), using the resource IDs in
/// `preference_rc.h` and the corresponding pages' nativeLang keys.
fn destination(style: &str) -> Option<(&'static str, u32)> {
    Some(match style {
        "Current line background colour" => ("Scintillas", 6653),
        "Multi-edit carets color" | "Multi-selected text color" => ("Scintillas2", 6522),
        "Caret colour" => ("Scintillas", 6216),
        "Edge colour" => ("MarginsBorderEdge", 6238),
        "Line number margin" => ("MarginsBorderEdge", 6206),
        "Bookmark margin" => ("MarginsBorderEdge", 6207),
        "Change History margin"
        | "Change History modified"
        | "Change History revert modified"
        | "Change History revert origin"
        | "Change History saved" => ("MarginsBorderEdge", 6295),
        "Fold" | "Fold active" | "Fold margin" => ("MarginsBorderEdge", 6201),
        "Smart Highlighting" => ("Highlighting", 6326),
        "Tags match highlighting" => ("Highlighting", 6327),
        "Tags attribute" => ("Highlighting", 6328),
        "Mark Style 1" | "Mark Style 2" | "Mark Style 3" | "Mark Style 4" | "Mark Style 5" => {
            ("Highlighting", 6351)
        }
        "URL hovered" => ("Cloud", 6319),
        "EOL custom color" => ("Scintillas2", 6250),
        "Active tab focused indicator" | "Active tab unfocused indicator" => ("Tabbar", 6110),
        "Inactive tabs" => ("Tabbar", 6109),
        "Non-printing characters custom color" => ("Scintillas2", 6256),
        _ => return None,
    })
}

impl StyleConfigurator {
    pub(super) fn go_to_settings(&self, cx: &mut Context<Self>) -> Option<Button> {
        let style = self.session.styles().get(self.session.style)?;
        let (key, target) = destination(&style.name)?;
        Some(
            Button::new("style-go-to-settings", "Go to settings")
                .aria_role(gpui::accesskit::Role::Link)
                .style(ButtonStyle::Transparent)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_linked_preferences(key, target, window, cx);
                })),
        )
    }

    pub(super) fn linked_preferences(&self) -> Option<Entity<PreferencesDialog>> {
        Some(self.preferences_link.as_ref()?.dialog.clone())
    }

    fn open_linked_preferences(
        &mut self,
        key: &'static str,
        target: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.font_picker = None;
        self.color_picker = None;
        let dialog = cx.new(|cx| PreferencesDialog::new(Some(key), Some(target), window, cx));
        let focus = dialog.focus_handle(cx);
        let dismissed =
            cx.subscribe_in(&dialog, window, |this, _, _: &DismissEvent, window, cx| {
                this.preferences_link = None;
                this.session.apply(cx);
                this.fill(window, cx);
                window.focus(&this.focus, cx);
            });
        self.preferences_link = Some(PreferencesLink {
            dialog,
            _dismissed: dismissed,
        });
        cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        cx.notify();
    }
}
