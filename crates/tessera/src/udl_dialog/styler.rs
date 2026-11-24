//! The Styler dialog (`StylerDlg`, `UserDefineDialog.cpp:1818-2119`; `IDD_STYLER_POPUP_DLG`,
//! `UserDefineDialog.rc:253-295`) that each style row's Styler button opens (UDL-DLG-6). It edits
//! one style of the shown language at once, as `CPN_COLOURPICKED` does (`:2005-2097`), so open
//! documents in that language re-highlight; Cancel puts the style back (`:2007-2018`), OK keeps
//! it, and the UDL dialog writes it with the rest of its edits (UDL-DLG-5).

use editor::{Editor, EditorEvent};
use futures::StreamExt as _;
use gpui::{AnyElement, ClickEvent, Context, Entity, Subscription, Task, Window};
use npp_core::style_config::{FONT_SIZES, font_size_for_index, shown_size};
use npp_core::udl;
use settings::Settings as _;
use ui::{Button, ButtonSize, Label, LabelSize, ToggleState, h_flex, prelude::*, v_flex};

use super::{Tab, UdlDialog};
use crate::configurator::font_panel::{Font, FontChange, FontPanel};
use crate::dialog;

/// `FONTSTYLE_*` (`NppConstants.h:304-307`).
pub(crate) const BOLD: i32 = 1;
pub(crate) const ITALIC: i32 = 2;
pub(crate) const UNDERLINE: i32 = 4;
/// `COLORSTYLE_*` (`NppConstants.h:312-313`).
const FOREGROUND: i32 = 1;
const BACKGROUND: i32 = 2;
/// `SCE_USER_MASK_NESTING_KEYWORD1` (`SciLexer.h:2469`).
pub(crate) const NESTING_KEYWORD1: i32 = 0x400;

/// The nesting boxes in the resource's columns (`UserDefineDialog.rc:269-294`) and the bit each
/// sets (`nestingMapper`, `UserDefineDialog.h:178-198`; `SciLexer.h:2459-2485`).
const NESTERS: [(&str, &str, i32); 21] = [
    ("udl-nest-d1", "Delimiter 1", 0x1),
    ("udl-nest-d2", "Delimiter 2", 0x2),
    ("udl-nest-d3", "Delimiter 3", 0x4),
    ("udl-nest-d4", "Delimiter 4", 0x8),
    ("udl-nest-d5", "Delimiter 5", 0x10),
    ("udl-nest-d6", "Delimiter 6", 0x20),
    ("udl-nest-d7", "Delimiter 7", 0x40),
    ("udl-nest-d8", "Delimiter 8", 0x80),
    ("udl-nest-k1", "Keyword 1", NESTING_KEYWORD1),
    ("udl-nest-k2", "Keyword 2", 0x800),
    ("udl-nest-k3", "Keyword 3", 0x1000),
    ("udl-nest-k4", "Keyword 4", 0x2000),
    ("udl-nest-k5", "Keyword 5", 0x4000),
    ("udl-nest-k6", "Keyword 6", 0x8000),
    ("udl-nest-k7", "Keyword 7", 0x10000),
    ("udl-nest-k8", "Keyword 8", 0x20000),
    ("udl-nest-comment", "Comment", 0x100),
    ("udl-nest-comment-line", "Comment line", 0x200),
    ("udl-nest-op1", "Operators 1", 0x0100_0000),
    ("udl-nest-op2", "Operators 2", 0x0200_0000),
    ("udl-nest-numbers", "Numbers", 0x0400_0000),
];

/// Every bit a nesting box sets: a change keeps only these (`:2084-2090`).
const NESTING_MASK: i32 = {
    let mut mask = 0;
    let mut i = 0;
    while i < NESTERS.len() {
        mask |= NESTERS[i].2;
        i += 1;
    }
    mask
};

/// The Styler buttons of each tab, by style id, beside the group each sits by in the resource
/// (`UserDefineDialog.rc:28-198`; handlers `UserDefineDialog.cpp:194-214`, `:341-386`,
/// `:497-513`, `:706-758`).
pub(super) const BUTTONS: [(Tab, u8, &str); 24] = [
    (Tab::Folder, 0, "Default style"),
    (Tab::Folder, 13, "Folding in code 1 style"),
    (Tab::Folder, 14, "Folding in code 2 style"),
    (Tab::Folder, 15, "Folding in comment style"),
    (Tab::Keywords, 4, "1st group"),
    (Tab::Keywords, 5, "2nd group"),
    (Tab::Keywords, 6, "3rd group"),
    (Tab::Keywords, 7, "4th group"),
    (Tab::Keywords, 8, "5th group"),
    (Tab::Keywords, 9, "6th group"),
    (Tab::Keywords, 10, "7th group"),
    (Tab::Keywords, 11, "8th group"),
    (Tab::Comment, 2, "Comment line style"),
    (Tab::Comment, 1, "Comment style"),
    (Tab::Comment, 3, "Number style"),
    (Tab::Operators, 12, "Operators"),
    (Tab::Operators, 16, "Delimiter 1 style"),
    (Tab::Operators, 17, "Delimiter 2 style"),
    (Tab::Operators, 18, "Delimiter 3 style"),
    (Tab::Operators, 19, "Delimiter 4 style"),
    (Tab::Operators, 20, "Delimiter 5 style"),
    (Tab::Operators, 21, "Delimiter 6 style"),
    (Tab::Operators, 22, "Delimiter 7 style"),
    (Tab::Operators, 23, "Delimiter 8 style"),
];

/// The nesting kinds style `id` may hold: every kind for the comment and delimiter styles (the
/// constructor's default -1, `UserDefineDialog.h:440`), none for the others, whose buttons pass
/// `SCE_USER_MASK_NESTING_NONE`.
fn enabled_nesters(id: u8) -> i32 {
    match id {
        1 | 2 | 16..=23 => -1,
        _ => 0,
    }
}

/// An open Styler: the style it edits, the style as it was for Cancel (`_initialStyle`), and the
/// two colour fields.
pub(super) struct Styler {
    id: u8,
    initial: udl::Style,
    fg: Entity<Editor>,
    bg: Entity<Editor>,
    font_picker: Option<(FontPanel, Task<()>)>,
    _subscriptions: [Subscription; 2],
}

/// What the Styler shows, for tests.
#[cfg(test)]
pub(crate) struct State {
    pub font_enabled: bool,
    pub font_name: String,
    pub font_size: String,
    pub enabled_nesters: i32,
}

/// `RRGGBB`, as the UDL file stores a colour.
fn hex(colour: u32) -> String {
    format!("{:06X}", colour & 0xFF_FFFF)
}

/// Six hexadecimal digits; a text box stands in for the colour picker, as in the Style
/// Configurator (STYLE-CONF-7).
fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

/// The check state of the Bold, Italic and Underline boxes: none for an unset style (`:1846`).
fn font_checks(style: &udl::Style) -> i32 {
    if style.font_style == -1 {
        0
    } else {
        style.font_style & (BOLD | ITALIC | UNDERLINE)
    }
}

impl UdlDialog {
    fn style(&self, id: u8) -> Option<&udl::Style> {
        self.lang().styles.iter().find(|style| style.id == id)
    }

    fn style_mut(&mut self, id: u8) -> Option<&mut udl::Style> {
        self.lang_mut()
            .styles
            .iter_mut()
            .find(|style| style.id == id)
    }

    /// A Styler button (`WM_INITDIALOG`, `:1825-1914`). On a language never loaded from a file
    /// every style first takes the theme's Default Style colours with a transparent background,
    /// and the language is set (`_isUnset`, `:1837-1844`; `startAtTheme`,
    /// `Parameters.cpp:9573-9595`). Then an unset colour becomes black or white (`:1880-1884`),
    /// and Cancel goes back to the style as it was before that.
    pub(crate) fn open_styler(&mut self, id: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.lang().unset {
            let (fg, bg) = crate::highlight::default_colours(cx);
            let lang = self.lang_mut();
            for style in &mut lang.styles {
                style.fg = fg;
                style.bg = bg;
                style.color_style = FOREGROUND;
            }
            lang.unset = false;
        }
        let Some(initial) = self.style(id).cloned() else {
            return;
        };
        if (initial.fg == udl::NOT_USED || initial.bg == udl::NOT_USED)
            && let Some(style) = self.style_mut(id)
        {
            if style.fg == udl::NOT_USED {
                style.fg = 0x00_0000;
            }
            if style.bg == udl::NOT_USED {
                style.bg = 0xFF_FFFF;
            }
        }
        let shown = self.style(id).cloned().unwrap_or_else(|| initial.clone());
        let fg = dialog::field(&hex(shown.fg), window, cx);
        let bg = dialog::field(&hex(shown.bg), window, cx);
        let watch =
            |editor: &Entity<Editor>, fore: bool, window: &mut Window, cx: &mut Context<Self>| {
                cx.subscribe_in(
                    editor,
                    window,
                    move |this, _, event: &EditorEvent, _, cx| {
                        if matches!(event, EditorEvent::BufferEdited) {
                            this.typed_colour(fore, cx);
                        }
                    },
                )
            };
        let subscriptions = [watch(&fg, true, window, cx), watch(&bg, false, window, cx)];
        self.styler = Some(Styler {
            id,
            initial,
            fg,
            bg,
            font_picker: None,
            _subscriptions: subscriptions,
        });
        self.changed(cx);
    }

    /// The change every Styler control makes (`CPN_COLOURPICKED`, `:2005-2097`): `edit` on the
    /// style as its boxes show it, whose font style and nesting are read back from the boxes
    /// (`:2076-2090`), then a repaint.
    fn edit_style(&mut self, edit: impl FnOnce(&mut udl::Style), cx: &mut Context<Self>) {
        let Some(id) = self.styler.as_ref().map(|styler| styler.id) else {
            return;
        };
        let Some(style) = self.style_mut(id) else {
            return;
        };
        style.font_style = font_checks(style);
        style.nesting &= NESTING_MASK;
        edit(style);
        self.changed(cx);
    }

    /// A colour typed into the foreground or background field; one that is not six hexadecimal
    /// digits changes nothing. A colour leaves Transparent as it is (`ColourPicker`'s
    /// `WM_PICKUP_COLOR`, `ColourPicker.cpp:176-185`).
    fn typed_colour(&mut self, fore: bool, cx: &mut Context<Self>) {
        let Some(styler) = &self.styler else { return };
        let field = if fore { &styler.fg } else { &styler.bg };
        let Some(colour) = parse_hex(&dialog::text(field, cx)) else {
            return;
        };
        self.edit_style(
            |style| {
                if fore {
                    style.fg = colour;
                } else {
                    style.bg = colour;
                }
            },
            cx,
        );
    }

    /// Bold, Italic or Underline (`:2076-2082`).
    pub(crate) fn toggle_font_style(&mut self, bit: i32, cx: &mut Context<Self>) {
        if let Some(styler) = self.styler.as_mut() {
            styler.font_picker = None;
        }
        self.edit_style(|style| style.font_style ^= bit, cx);
    }

    /// Picks a point size from [`FONT_SIZES`] (index 0 clears to inherit).
    pub(crate) fn set_styler_font_size(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(styler) = self.styler.as_mut() {
            styler.font_picker = None;
        }
        let size = font_size_for_index(index);
        self.edit_style(|style| style.font_size = size, cx);
    }

    /// Sets the UDL style's font name directly (empty clears to inherit).
    pub(crate) fn set_styler_font_name(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(styler) = self.styler.as_mut() {
            styler.font_picker = None;
        }
        self.edit_style(|style| style.font_name = name.to_owned(), cx);
    }

    /// Applies an edit delivered by the native macOS Fonts panel.
    pub(crate) fn apply_styler_font_change(&mut self, change: FontChange, cx: &mut Context<Self>) {
        self.edit_style(
            |style| {
                if let Some(family) = &change.family {
                    style.font_name = family.clone();
                }
                if let Some(points) = change.points {
                    style.font_size = points;
                }
                if let Some(bold) = change.bold {
                    if bold {
                        style.font_style |= BOLD;
                    } else {
                        style.font_style &= !BOLD;
                    }
                }
                if let Some(italic) = change.italic {
                    if italic {
                        style.font_style |= ITALIC;
                    } else {
                        style.font_style &= !ITALIC;
                    }
                }
            },
            cx,
        );
    }

    /// Opens the macOS Fonts panel for the Styler's current UDL style.
    fn choose_styler_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.styler.as_ref().map(|styler| styler.id) else {
            return;
        };
        if let Some(styler) = self.styler.as_mut() {
            styler.font_picker = None;
        }
        let Some(style) = self.style(id).cloned() else {
            return;
        };
        let settings = theme_settings::ThemeSettings::get_global(cx);
        let installed = theme::FontFamilyCache::global(cx).list_font_families(cx);
        let normalized = npp_core::theme::normalize_font_name(&style.font_name);
        let resolved = if normalized.is_empty() {
            crate::themes::resolve_font(Some(settings.buffer_font.family.as_ref()), &installed)
        } else {
            crate::themes::resolve_font(Some(normalized), &installed)
        };
        let points = if style.font_size > 0 {
            style.font_size
        } else {
            let size: f32 = settings.buffer_font_size_settings().into();
            (size * 72. / 96.).round().clamp(1., 1024.) as i32
        };
        let checks = font_checks(&style);
        let weight = resolved.weight.unwrap_or_else(|| {
            if normalized.is_empty() {
                settings.buffer_font.weight.0.round().clamp(100.0, 900.0) as u16
            } else {
                400
            }
        });
        let selection = Font {
            family: resolved.family,
            postscript_name: resolved.postscript_name,
            weight,
            points,
            bold: checks & BOLD != 0,
            italic: checks & ITALIC != 0 || resolved.italic.unwrap_or(false),
        };
        let Some((panel, mut changes)) = FontPanel::open(&selection) else {
            return;
        };
        let task = cx.spawn_in(window, async move |view, cx| {
            while let Some(change) = changes.next().await {
                if !matches!(
                    cx.update(|_, cx| {
                        view.update(cx, |this, cx| this.apply_styler_font_change(change, cx))
                    }),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        });
        if let Some(styler) = self.styler.as_mut() {
            styler.font_picker = Some((panel, task));
        }
    }

    /// A Transparent box (`:2030-2053`): the colour is kept and not painted.
    pub(crate) fn toggle_transparent(&mut self, fore: bool, cx: &mut Context<Self>) {
        let bit = if fore { FOREGROUND } else { BACKGROUND };
        self.edit_style(|style| style.color_style ^= bit, cx);
    }

    /// A nesting box; a disabled one does nothing (`:1908`).
    pub(crate) fn toggle_nesting(&mut self, bit: i32, cx: &mut Context<Self>) {
        let Some(id) = self.styler.as_ref().map(|styler| styler.id) else {
            return;
        };
        if enabled_nesters(id) & bit == 0 {
            return;
        }
        self.edit_style(|style| style.nesting ^= bit, cx);
    }

    /// OK (`:2020-2025`): the edits stay.
    pub(crate) fn styler_ok(&mut self, cx: &mut Context<Self>) {
        self.styler = None;
        cx.notify();
    }

    /// Cancel or closing the Styler (`:2007-2018`, `:2101-2113`): the style as it was.
    pub(crate) fn styler_cancel(&mut self, cx: &mut Context<Self>) {
        let Some(styler) = self.styler.take() else {
            return;
        };
        if let Some(style) = self.style_mut(styler.id) {
            *style = styler.initial;
        }
        self.changed(cx);
    }

    #[cfg(test)]
    pub(crate) fn styler_state(&self, _: &gpui::App) -> Option<State> {
        let id = self.styler.as_ref()?.id;
        let style = self.style(id)?;
        Some(State {
            font_enabled: true,
            font_name: style.font_name.clone(),
            font_size: if style.font_size <= 0 {
                String::new()
            } else {
                style.font_size.to_string()
            },
            enabled_nesters: enabled_nesters(id),
        })
    }

    #[cfg(test)]
    pub(crate) fn styler_field(&self, fore: bool) -> Option<Entity<Editor>> {
        let styler = self.styler.as_ref()?;
        Some(if fore {
            styler.fg.clone()
        } else {
            styler.bg.clone()
        })
    }

    /// The Styler buttons of the tab shown.
    pub(super) fn styler_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = h_flex()
            .flex_wrap()
            .gap_1()
            .child(Label::new("Styler").size(LabelSize::Small));
        for (tab, id, label) in BUTTONS {
            if tab != self.tab {
                continue;
            }
            row = row.child(
                Button::new(("udl-styler", usize::from(id)), label).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| this.open_styler(id, window, cx),
                )),
            );
        }
        row
    }

    /// The Styler in place of the UDL dialog's controls while it is open, as Notepad++'s modal
    /// popup takes the input (`doDialog`, `UserDefineDialog.h:454-456`).
    pub(super) fn styler_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let styler = self.styler.as_ref()?;
        let style = self.style(styler.id)?;
        let toggle = |on: bool| ToggleState::from(on);
        let checks = font_checks(style);
        let mut fonts = h_flex().gap_2();
        for (id, label, bit) in [
            ("udl-styler-bold", "Bold", BOLD),
            ("udl-styler-italic", "Italic", ITALIC),
            ("udl-styler-underline", "Underline", UNDERLINE),
        ] {
            fonts = fonts.child(dialog::check(id, label, checks & bit != 0).on_click(
                cx.listener(move |this, _: &ToggleState, _, cx| this.toggle_font_style(bit, cx)),
            ));
        }
        let font_label = {
            let normalized = npp_core::theme::normalize_font_name(&style.font_name);
            if normalized.is_empty() {
                "Default font".to_owned()
            } else {
                let installed = theme::FontFamilyCache::global(cx).list_font_families(cx);
                let resolved = crate::themes::resolve_font(Some(normalized), &installed);
                if resolved.matched {
                    resolved.display_name
                } else {
                    normalized.to_owned()
                }
            }
        };
        let selected_size = shown_size(style.font_size);
        let size_picker = h_flex().id("udl-styler-size").flex_wrap().gap_1().children(
            FONT_SIZES.iter().enumerate().map(|(index, size)| {
                Button::new(
                    ("udl-styler-size", index),
                    if size.is_empty() { "-" } else { *size },
                )
                .size(ButtonSize::Compact)
                .toggle_state(selected_size == Some(index))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_styler_font_size(index, cx)
                }))
            }),
        );
        let well = |id: &'static str,
                    label: &'static str,
                    fore: bool,
                    field: &Entity<Editor>,
                    cx: &mut Context<Self>| {
            let (bit, colour) = if fore {
                (FOREGROUND, style.fg)
            } else {
                (BACKGROUND, style.bg)
            };
            let on = style.color_style & bit != 0;
            h_flex()
                .gap_2()
                .child(Label::new(label))
                .child(dialog::boxed(field, cx).w(rems(6.)))
                .child(div().size_4().bg(if on {
                    gpui::rgb(colour & 0xFF_FFFF).into()
                } else {
                    gpui::transparent_black()
                }))
                .child(
                    ui::Checkbox::new(id, toggle(!on))
                        .label("Transparent")
                        .on_click(cx.listener(move |this, _: &ToggleState, _, cx| {
                            this.toggle_transparent(fore, cx)
                        })),
                )
        };
        let allowed = enabled_nesters(styler.id);
        let mut nesting = h_flex().flex_wrap().gap_2();
        for (id, label, bit) in NESTERS {
            nesting = nesting.child(
                dialog::check(id, label, style.nesting & bit != 0)
                    .disabled(allowed & bit == 0)
                    .on_click(cx.listener(move |this, _: &ToggleState, _, cx| {
                        this.toggle_nesting(bit, cx)
                    })),
            );
        }
        Some(
            v_flex()
                .key_context("UdlStyler")
                .track_focus(&self.focus)
                .w(rems(36.))
                .p_3()
                .gap_2()
                .elevation_3(cx)
                .child(Label::new("Styler Dialog").size(LabelSize::Large))
                .child(Label::new("Font options"))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(Label::new("Name:"))
                        .child(
                            Button::new("udl-styler-font", font_label).on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| {
                                    this.choose_styler_font(window, cx)
                                },
                            )),
                        )
                        .when(!style.font_name.is_empty(), |row| {
                            row.child(Button::new("udl-styler-font-clear", "Reset").on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.set_styler_font_name("", cx)
                                }),
                            ))
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(Label::new("Size:"))
                        .child(size_picker),
                )
                .child(fonts)
                .child(well(
                    "udl-styler-fg-transparent",
                    "Foreground color:",
                    true,
                    &styler.fg,
                    cx,
                ))
                .child(well(
                    "udl-styler-bg-transparent",
                    "Background color:",
                    false,
                    &styler.bg,
                    cx,
                ))
                .child(Label::new("Nesting"))
                .child(nesting)
                .child(
                    h_flex()
                        .gap_1()
                        .justify_end()
                        .child(Button::new("udl-styler-ok", "OK").on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.styler_ok(cx)),
                        ))
                        .child(Button::new("udl-styler-cancel", "Cancel").on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.styler_cancel(cx)),
                        )),
                )
                .on_action(cx.listener(|this, _: &menu::Cancel, _, cx| this.styler_cancel(cx)))
                .into_any_element(),
        )
    }
}
