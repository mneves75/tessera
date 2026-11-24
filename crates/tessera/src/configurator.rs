//! Settings > Style Configurator... (`IDM_LANGSTYLE_CONFIG_DLG`, M4 ticket 6; chapter
//! `docs/spec/02-formats/stylers.md`, STYLE-CONF-1..7): the styles of the current appearance,
//! edited with a live preview, saved to the user's styles file or restored on cancel
//! (`WinControls/ColourPicker/WordStyleDlg.cpp`). What each control shows and how an edit changes
//! a style is `npp_core::style_config`'s.

use editor::{Editor, EditorEvent};
use futures::StreamExt;
use gpui::{
    AnyWindowHandle, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, Render, Subscription, Task, WeakEntity, Window,
};
use npp_core::{
    formats::{
        langs::Langs,
        stylers::{Colour, Style, Stylers},
    },
    style_config::{self, FONT_SIZES, FontStyle, Panel},
};
use settings::Settings as _;
use ui::{
    Button, ButtonLike, ButtonSize, ButtonStyle, Checkbox, Label, LabelSize, ListItem, ToggleState,
    Tooltip, prelude::*,
};
use util::ResultExt as _;
use workspace::{DismissDecision, ModalView, Workspace};

use crate::highlight::{self, Defaults};
mod color_panel;
pub(crate) mod font_panel;
mod preferences_link;
mod theme_picker;
use color_panel::ColorPanel;
use font_panel::{Font, FontChange, FontPanel};

/// The first entry of the language list (`loadLangListFromNppParam`, `WordStyleDlg.cpp:635`).
const GLOBAL_STYLES: &str = "Global Styles";

/// The styles being edited, and what Cancel restores (STYLE-CONF-4..6).
struct Session {
    langs: Langs,
    /// The appearance whose styles are edited, fixed at open.
    dark: bool,
    /// The styles at open, or at the last save.
    before: Stylers,
    working: Stylers,
    /// `working.lexers` in Notepad++'s order (`LexerStylerArray::sort`).
    order: Vec<usize>,
    /// The language list's selection: 0 is the global styles.
    lexer: usize,
    style: usize,
    dirty: bool,
}

/// The *Global override* style's seven checks (`WordStyleDlg.rc:67-73`) and the
/// `globalOverride` attribute each sets (`:432-489`).
pub(crate) const GLOBAL_CHECKS: [(&str, &str); 7] = [
    ("fg", "Force foreground color for all styles"),
    ("bg", "Force background color for all styles"),
    ("font", "Force font choice for all styles"),
    ("fontSize", "Force font size choice for all styles"),
    ("bold", "Force bold choice for all styles"),
    ("italic", "Force italic choice for all styles"),
    ("underline", "Force underline choice for all styles"),
];

/// A `globalOverride` attribute's value now.
fn override_value(attr: &str, cx: &App) -> String {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| preferences.config.value("globalOverride", Some(attr)))
        .unwrap_or("no")
        .to_owned()
}

impl Session {
    fn open(cx: &App) -> Session {
        let (defaults, dark) = highlight::current(cx);
        let stylers = if dark {
            defaults.dark.clone()
        } else {
            defaults.light.clone()
        };
        let order = stylers
            .sorted_lexers()
            .filter_map(|sorted| {
                stylers
                    .lexers
                    .iter()
                    .position(|lexer| std::ptr::eq(lexer, sorted))
            })
            .collect();
        Session {
            langs: defaults.langs.clone(),
            dark,
            before: stylers.clone(),
            working: stylers,
            order,
            lexer: 0,
            style: 0,
            dirty: false,
        }
    }

    /// The language list (`:630-650`).
    fn lexer_names(&self) -> Vec<String> {
        std::iter::once(GLOBAL_STYLES.to_owned())
            .chain(
                self.order
                    .iter()
                    .map(|&index| self.working.lexers[index].desc.clone()),
            )
            .collect()
    }

    /// The selected lexer's index in `working.lexers`, `None` for the global styles.
    fn current_lexer(&self) -> Option<usize> {
        self.lexer.checked_sub(1).map(|index| self.order[index])
    }

    /// The style list of the selected entry (`setStyleListFromLexer`, `:1044-1051`).
    fn styles(&self) -> &[Style] {
        match self.current_lexer() {
            Some(index) => &self.working.lexers[index].styles,
            None => &self.working.widgets,
        }
    }

    /// The controls for the selected style; config.xml's `selectedTextForegroundSingleColor` is
    /// read each time, so Preferences' box takes effect at once (`syncWithSelFgSingleColorCtrl`,
    /// `WordStyleDlg.cpp:1183-1195`).
    fn panel(&self, cx: &App) -> Option<Panel> {
        let selected_fg_single =
            cx.try_global::<crate::preferences::Preferences>()
                .and_then(|preferences| {
                    preferences.config.value(
                        "ScintillaPrimaryView",
                        Some("selectedTextForegroundSingleColor"),
                    )
                })
                == Some("yes");
        let style = self.styles().get(self.style)?;
        let lexer = self
            .current_lexer()
            .map(|index| &self.working.lexers[index]);
        Some(style_config::panel(
            style,
            lexer,
            &self.langs,
            selected_fg_single,
        ))
    }

    /// Applies `edit` to the selected style; whether that changed it. A box refilled from the
    /// style it shows, whose change event comes after the refill, so changes nothing.
    fn edit(&mut self, edit: impl FnOnce(&mut Style)) -> bool {
        let index = self.style;
        let style = match self.current_lexer() {
            Some(lexer) => self.working.lexers[lexer].styles.get_mut(index),
            None => self.working.widgets.get_mut(index),
        };
        let Some(style) = style else {
            return false;
        };
        let before = style.clone();
        edit(style);
        let changed = *style != before;
        self.dirty |= changed;
        changed
    }

    fn user_ext(&self) -> Option<&str> {
        self.current_lexer()
            .map(|index| self.working.lexers[index].user_ext.as_str())
    }

    fn set_user_ext(&mut self, text: &str) -> bool {
        let Some(index) = self.current_lexer() else {
            return false;
        };
        let lexer = &mut self.working.lexers[index];
        let before = lexer.user_ext.clone();
        style_config::set_user_ext(lexer, text);
        let changed = lexer.user_ext != before;
        self.dirty |= changed;
        changed
    }

    /// The styles painted with `stylers` in the edited appearance's place.
    fn defaults(&self, stylers: &Stylers, cx: &App) -> Defaults {
        let (current, _) = highlight::current(cx);
        let (light, dark) = if self.dark {
            (current.light.clone(), stylers.clone())
        } else {
            (stylers.clone(), current.dark.clone())
        };
        Defaults {
            langs: current.langs.clone(),
            light,
            dark,
            udls: current.udls.clone(),
            params: current.params,
        }
    }

    /// `apply` (`:1356-1380`): every view repaints with the edited styles.
    fn apply(&self, cx: &mut App) {
        let defaults = self.defaults(&self.working, cx);
        highlight::set_styles(defaults, cx);
    }

    /// `IDCANCEL` (`:338-380`): the styles at open come back, when anything changed.
    fn restore(&mut self, cx: &mut App) {
        if !self.dirty {
            return;
        }
        self.working = self.before.clone();
        self.dirty = false;
        let defaults = self.defaults(&self.before, cx);
        highlight::set_styles(defaults, cx);
    }
}

/// A text box of the dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Fg,
    Bg,
    Ext,
    DefaultKeywords,
    Keywords,
}

/// The dialog, a workspace modal. Dismissing it any way but Save & Close is Cancel.
pub struct StyleConfigurator {
    focus: FocusHandle,
    session: Session,
    pub(crate) fg: Entity<Editor>,
    pub(crate) bg: Entity<Editor>,
    font_picker: Option<(FontPanel, Task<()>)>,
    color_picker: Option<(ColorPanel, Task<()>)>,
    theme_picker: theme_picker::ThemePicker,
    preferences_link: Option<preferences_link::PreferencesLink>,
    transparent: bool,
    opacity: u8,
    pub(crate) ext: Entity<Editor>,
    pub(crate) keywords: Entity<Editor>,
    default_keywords: Entity<Editor>,
    saved: bool,
    _subscriptions: Vec<Subscription>,
}

/// The open Style Configurator, the one owner of the preview: Notepad++ has a single
/// `WordStyleDlg` (`Notepad_plus.h:363`).
struct Open {
    dialog: WeakEntity<StyleConfigurator>,
    window: AnyWindowHandle,
    zoom: gpui::Pixels,
    pending_zoom: bool,
}

impl Global for Open {}

pub(crate) fn preview_zoom(
    old_size: gpui::Pixels,
    actual_size: gpui::Pixels,
    cx: &mut App,
) -> Option<gpui::Pixels> {
    if !cx.has_global::<Open>() {
        return None;
    }
    let open = cx.global_mut::<Open>();
    if !open.pending_zoom && theme_settings::clamp_font_size(old_size + open.zoom) != actual_size {
        open.zoom = actual_size - old_size;
    }
    Some(open.zoom)
}

pub(crate) fn set_preview_zoom_pending(pending: bool, cx: &mut App) {
    if cx.has_global::<Open>() {
        cx.global_mut::<Open>().pending_zoom = pending;
    }
}

impl StyleConfigurator {
    /// `IDM_LANGSTYLE_CONFIG_DLG` (`NppCommands.cpp:3898-3912`): `doDialog` shows the one dialog
    /// (`WordStyleDlg.cpp:1372-1384`). With it open, in this window or another, the command
    /// brings it forward instead of opening a second.
    pub fn show(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let open = cx
            .try_global::<Open>()
            .and_then(|open| Some((open.dialog.upgrade()?, open.window)));
        let Some((dialog, handle)) = open else {
            workspace.toggle_modal(window, cx, StyleConfigurator::new);
            return;
        };
        if handle == window.window_handle() {
            window.focus(&dialog.focus_handle(cx), cx);
            return;
        }
        // Another window cannot be updated from inside this one's update.
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    window.focus(&dialog.focus_handle(cx), cx);
                })
                .log_err();
        });
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        let mut field = |which: Field, window: &mut Window, cx: &mut Context<Self>| {
            let editor = if which == Field::Keywords {
                crate::dialog::text_box(false, window, cx)
            } else {
                cx.new(|cx| Editor::single_line(window, cx))
            };
            subscriptions.push(cx.subscribe_in(
                &editor,
                window,
                move |this, _, event: &EditorEvent, window, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        this.edited(which, window, cx);
                    }
                },
            ));
            editor
        };
        let fg = field(Field::Fg, window, cx);
        let bg = field(Field::Bg, window, cx);
        let ext = field(Field::Ext, window, cx);
        let keywords = field(Field::Keywords, window, cx);
        let mut this = StyleConfigurator {
            focus: cx.focus_handle(),
            session: Session::open(cx),
            fg,
            bg,
            font_picker: None,
            color_picker: None,
            theme_picker: Default::default(),
            preferences_link: None,
            transparent: false,
            opacity: 150,
            ext,
            keywords,
            default_keywords: crate::dialog::text_box(true, window, cx),
            saved: false,
            _subscriptions: subscriptions,
        };
        let font = theme_settings::ThemeSettings::get_global(cx);
        let zoom = font.buffer_font_size(cx) - font.buffer_font_size_settings();
        cx.set_global(Open {
            dialog: cx.entity().downgrade(),
            window: window.window_handle(),
            zoom,
            pending_zoom: false,
        });
        // Closing the window removes it and its modal without a dismissal
        // (`multi_workspace.rs:555`): that is Cancel too.
        let dialog = cx.entity().downgrade();
        let id = window.window_handle().window_id();
        this._subscriptions
            .push(cx.on_window_closed(move |cx, closed| {
                if closed != id {
                    return;
                }
                if let Some(dialog) = dialog.upgrade() {
                    dialog.update(cx, |this, cx| this.dismissed(cx));
                }
            }));
        this.fill(window, cx);
        this
    }

    fn editor(&self, which: Field) -> &Entity<Editor> {
        match which {
            Field::Fg => &self.fg,
            Field::Bg => &self.bg,
            Field::Ext => &self.ext,
            Field::DefaultKeywords => &self.default_keywords,
            Field::Keywords => &self.keywords,
        }
    }

    /// The boxes from the selected style (`setVisualFromStyleList`, `:1198-1354`).
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.session.panel(cx);
        let hex = |colour: Option<[u8; 3]>| {
            colour.map_or(String::new(), |[r, g, b]| format!("{r:02X}{g:02X}{b:02X}"))
        };
        let texts = [
            (
                Field::Fg,
                panel.as_ref().map_or(String::new(), |p| hex(p.fg.colour)),
            ),
            (
                Field::Bg,
                panel.as_ref().map_or(String::new(), |p| hex(p.bg.colour)),
            ),
            (
                Field::Ext,
                self.session.user_ext().unwrap_or_default().to_owned(),
            ),
            (
                Field::DefaultKeywords,
                panel
                    .as_ref()
                    .and_then(|p| p.keywords.as_ref())
                    .map_or(String::new(), |k| k.default.clone()),
            ),
            (
                Field::Keywords,
                panel
                    .as_ref()
                    .and_then(|p| p.keywords.as_ref())
                    .map_or(String::new(), |k| k.user.clone()),
            ),
        ];
        // Refilling is no edit (`setStyleListFromLexer`, `:1022-1036`): see `Session::edit`.
        for (which, text) in texts {
            let editor = self.editor(which).clone();
            let read_only = which == Field::DefaultKeywords
                || (which == Field::Fg && !self.colour_editable(true, cx));
            editor.update(cx, |editor, cx| {
                if editor.text(cx) != text {
                    editor.set_text(text, window, cx);
                }
                editor.set_read_only(read_only);
            });
        }
        cx.notify();
    }

    /// A box's text changed (`EN_CHANGE`, `:285-305`, and the colour picker's
    /// `WM_COMMAND`, `:526-560`): the style changes and every view repaints.
    fn edited(&mut self, which: Field, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor(which).read(cx).text(cx);
        let panel = self.session.panel(cx);
        let changed = match which {
            Field::Fg | Field::Bg => {
                let fore = which == Field::Fg;
                parse_hex(&text).is_some_and(|colour| self.edit_colour(fore, colour, cx))
            }
            Field::Ext => self.session.set_user_ext(&text),
            Field::DefaultKeywords => false,
            Field::Keywords => {
                panel.as_ref().is_some_and(|p| p.keywords.is_some())
                    && self
                        .session
                        .edit(|style| style_config::set_user_keywords(style, &text))
            }
        };
        if changed {
            self.session.apply(cx);
            cx.notify();
        }
    }

    /// The language list's selection (`IDC_LANGUAGES_COMBO`, `:509-519`).
    pub(crate) fn select_lexer(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index > self.session.order.len() {
            return;
        }
        self.font_picker = None;
        self.color_picker = None;
        self.session.lexer = index;
        self.session.style = 0;
        self.fill(window, cx);
    }

    /// The style list's selection (`IDC_STYLES_LIST`, `:520-523`).
    pub(crate) fn select_style(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.session.styles().len() {
            return;
        }
        self.font_picker = None;
        self.color_picker = None;
        self.session.style = index;
        self.fill(window, cx);
    }

    pub(crate) fn lexer_names(&self) -> Vec<String> {
        self.session.lexer_names()
    }

    pub(crate) fn style_names(&self) -> Vec<String> {
        self.session
            .styles()
            .iter()
            .map(|style| style.name.clone())
            .collect()
    }

    /// Save & Close is enabled only once something changed (`:1036`).
    pub(crate) fn can_save(&self, cx: &App) -> bool {
        self.session.dirty
            || self.theme_changed()
            || cx
                .try_global::<crate::preferences::Preferences>()
                .is_some_and(crate::preferences::Preferences::style_override_pending)
    }

    /// A colour well's check (`IDC_FG_CHECK`, `IDC_BG_CHECK`).
    fn set_well(&mut self, fore: bool, on: bool, cx: &mut Context<Self>) {
        let changed = self.session.edit(|style| {
            let colour = if fore { style.fg } else { style.bg };
            style_config::set_colour(style, fore, colour, on)
        });
        if changed {
            self.session.apply(cx);
            cx.notify();
        }
    }

    fn displayed_font_name(&self, style: Option<&Style>, cx: &App) -> String {
        let raw = style.and_then(|style| style.font_name.as_deref());
        let is_default =
            self.session.lexer == 0 && style.is_some_and(|style| style.name == "Default Style");
        let normalized = raw.map(npp_core::theme::normalize_font_name).unwrap_or("");
        let installed = theme::FontFamilyCache::global(cx).list_font_families(cx);
        if is_default {
            if normalized.is_empty() {
                let settings = theme_settings::ThemeSettings::get_global(cx);
                return gpui::font_name_with_fallbacks(&settings.buffer_font.family, "Menlo")
                    .to_owned();
            }
            return crate::themes::resolve_font(Some(normalized), &installed).display_name;
        }
        if normalized.is_empty() {
            return "Default font".to_owned();
        }
        let resolved = crate::themes::resolve_font(Some(normalized), &installed);
        if resolved.matched {
            resolved.display_name
        } else {
            normalized.to_owned()
        }
    }

    fn choose_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.font_picker = None;
        self.color_picker = None;
        let Some(style) = self.session.styles().get(self.session.style) else {
            return;
        };
        let Some(family) = style.font_name.as_deref() else {
            return;
        };
        let settings = theme_settings::ThemeSettings::get_global(cx);
        let default = self.session.lexer == 0 && style.name == "Default Style";
        let installed = theme::FontFamilyCache::global(cx).list_font_families(cx);
        let normalized = npp_core::theme::normalize_font_name(family);
        let raw_face = if normalized.is_empty() {
            self.session
                .working
                .widget("Default Style")
                .and_then(|widget| widget.font_name.as_deref())
                .filter(|name| !npp_core::theme::normalize_font_name(name).is_empty())
                .unwrap_or(settings.buffer_font.family.as_ref())
        } else {
            normalized
        };
        let resolved = crate::themes::resolve_font(Some(raw_face), &installed);
        let typography = if style.font_style == -1 {
            self.session
                .working
                .widget("Default Style")
                .unwrap_or(style)
        } else {
            style
        };
        let traits = style_config::panel(typography, None, &self.session.langs, false);
        let points = if !default && style.font_size > 0 {
            style.font_size
        } else {
            let size: f32 = settings.buffer_font_size_settings().into();
            (size * 72. / 96.).round().clamp(1., 1024.) as i32
        };
        let selection = Font {
            family: resolved.family,
            postscript_name: resolved.postscript_name,
            weight: resolved.weight.unwrap_or(400),
            points,
            bold: traits.bold,
            italic: traits.italic || resolved.italic.unwrap_or(false),
        };
        let Some((panel, mut changes)) = FontPanel::open(&selection) else {
            return;
        };
        let task = cx.spawn_in(window, async move |view, cx| {
            while let Some(change) = changes.next().await {
                if !matches!(
                    cx.update(|_, cx| {
                        view.update(cx, |this, cx| this.apply_font_change(change, cx))
                    }),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        });
        self.font_picker = Some((panel, task));
    }

    fn colour_editable(&self, fore: bool, cx: &App) -> bool {
        !fore
            || !self
                .session
                .styles()
                .get(self.session.style)
                .is_some_and(|style| {
                    style.name == "Selected text colour"
                        && !self.session.panel(cx).is_some_and(|panel| panel.fg.enabled)
                })
    }

    fn edit_colour(&mut self, fore: bool, colour: Colour, cx: &App) -> bool {
        if !self.colour_editable(fore, cx) {
            return false;
        }
        let Some(panel) = self.session.panel(cx) else {
            return false;
        };
        let well = if fore { panel.fg } else { panel.bg };
        self.session.edit(|style| {
            style_config::set_colour(style, fore, colour, well.on || well.colour.is_none())
        })
    }

    fn choose_colour(&mut self, fore: bool, rgb: [u8; 3], window: &Window, cx: &mut Context<Self>) {
        if !self.colour_editable(fore, cx) {
            return;
        }
        self.font_picker = None;
        self.color_picker = None;
        let Some((panel, mut changes)) = ColorPanel::open(rgb) else {
            return;
        };
        let task = cx.spawn_in(window, async move |view, cx| {
            while let Some([r, g, b]) = changes.next().await {
                if !matches!(
                    cx.update(|window, cx| {
                        view.update(cx, |this, cx| {
                            if this.edit_colour(fore, Colour(u32::from_le_bytes([r, g, b, 0])), cx)
                            {
                                this.session.apply(cx);
                                this.fill(window, cx);
                            }
                        })
                    }),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        });
        self.color_picker = Some((panel, task));
    }

    fn apply_font_change(&mut self, change: FontChange, cx: &mut Context<Self>) {
        let inherited_traits = self
            .session
            .working
            .widget("Default Style")
            .map_or(0, |style| style.font_style.max(0));
        if self.session.edit(|style| {
            if style.font_name.is_none() {
                return;
            }
            if let Some(family) = &change.family {
                style_config::set_font_name(style, family);
            }
            if let Some(points) = change.points {
                style.font_size = points;
            }
            if style.font_style == -1 && (change.bold.is_some() || change.italic.is_some()) {
                style.font_style = inherited_traits;
            }
            if let Some(bold) = change.bold {
                style_config::set_font_style(style, FontStyle::Bold, Some(bold));
            }
            if let Some(italic) = change.italic {
                style_config::set_font_style(style, FontStyle::Italic, Some(italic));
            }
        }) {
            self.session.apply(cx);
            cx.notify();
        }
    }

    /// Bold, italic or underline (`:311-327`).
    pub(crate) fn set_font_style(
        &mut self,
        which: FontStyle,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        self.font_picker = None;
        if self
            .session
            .edit(|style| style_config::set_font_style(style, which, Some(checked)))
        {
            self.session.apply(cx);
            cx.notify();
        }
    }

    /// A global override check (`IDC_GLOBAL_FG_CHECK`…`UNDERLINE_CHECK`, `:432-489`): the
    /// flag changes, the dialog is modified, and every view restyles at once.
    pub(crate) fn set_global_check(
        &mut self,
        attr: &'static str,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        let raw = if checked { "yes" } else { "no" };
        if cx.has_global::<crate::preferences::Preferences>()
            && cx
                .global_mut::<crate::preferences::Preferences>()
                .preview_style_override(attr, raw)
        {
            crate::preferences::apply(cx);
            cx.notify();
        }
    }

    /// A size of the size list (`IDC_FONTSIZE_COMBO`, `:504-508`).
    fn set_size(&mut self, index: usize, cx: &mut Context<Self>) {
        self.font_picker = None;
        if self
            .session
            .edit(|style| style_config::set_font_size(style, index))
        {
            self.session.apply(cx);
            cx.notify();
        }
    }

    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.save_theme(cx) {
            Ok(_) => {
                self.saved = true;
                cx.emit(DismissEvent);
            }
            Err(error) => {
                let answer = window.prompt(
                    gpui::PromptLevel::Critical,
                    "The Style Configurator could not save all changes.",
                    Some(&format!("{error:#}")),
                    &["OK"],
                    cx,
                );
                cx.background_spawn(answer).detach();
            }
        }
    }

    /// The dialog goes, by Save & Close, Cancel or its window closing: anything unsaved is
    /// restored (`IDCANCEL`, `:338-380`), and the preview has no owner any more.
    fn dismissed(&mut self, cx: &mut Context<Self>) {
        self.font_picker = None;
        self.color_picker = None;
        if !self.saved {
            self.restore_theme(cx);
        }
        let this = cx.entity().downgrade();
        if cx
            .try_global::<Open>()
            .is_some_and(|open| open.dialog == this)
        {
            cx.remove_global::<Open>();
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

/// Six hexadecimal digits, `RRGGBB`, as the colour Notepad++ holds (STYLE-CONF-7).
fn parse_hex(text: &str) -> Option<Colour> {
    let text = text.trim();
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Colour::from_attribute(text))
}

impl EventEmitter<DismissEvent> for StyleConfigurator {}

impl Focusable for StyleConfigurator {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.linked_preferences().map_or_else(
            || self.focus.clone(),
            |preferences| preferences.focus_handle(cx),
        )
    }
}

impl ModalView for StyleConfigurator {
    fn on_before_dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) -> DismissDecision {
        self.dismissed(cx);
        DismissDecision::Dismiss(true)
    }
}

impl Render for StyleConfigurator {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(preferences) = self.linked_preferences() {
            return preferences.into_any_element();
        }
        let panel = self.session.panel(cx);
        let border = cx.theme().colors().border;
        let surface = cx.theme().colors().surface_background;
        let lexers =
            self.lexer_names()
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    ListItem::new(("lexer", index))
                        .aria_role(gpui::accesskit::Role::Button)
                        .aria_label(name.clone())
                        .tooltip(Tooltip::text(name.clone()))
                        .toggle_state(index == self.session.lexer)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_lexer(index, window, cx)
                        }))
                        .child(Label::new(name).size(LabelSize::Small).line_clamp(1))
                })
                .collect::<Vec<_>>();
        let styles =
            self.style_names()
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    ListItem::new(("style", index))
                        .aria_role(gpui::accesskit::Role::Button)
                        .aria_label(name.clone())
                        .tooltip(Tooltip::text(name.clone()))
                        .toggle_state(index == self.session.style)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_style(index, window, cx)
                        }))
                        .child(Label::new(name).size(LabelSize::Small).line_clamp(1))
                })
                .collect::<Vec<_>>();
        let toggle = |on: bool| ToggleState::from(on);
        let mut controls = v_flex().flex_none().gap_2();
        if let Some(panel) = &panel {
            let style = self.session.styles().get(self.session.style);
            let family = self.displayed_font_name(style, cx);
            let foreground_editable = self.colour_editable(true, cx);
            let well = |id: &'static str,
                        label: &'static str,
                        fore: bool,
                        well: &style_config::Well,
                        editor: &Entity<Editor>,
                        cx: &mut Context<Self>| {
                let editable = !fore || foreground_editable;
                let rgb = well.colour.unwrap_or(if fore { [0; 3] } else { [255; 3] });
                let swatch = if fore {
                    "Choose foreground color"
                } else {
                    "Choose background color"
                };
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Checkbox::new(id, toggle(well.on))
                            .label(label)
                            .disabled(!well.enabled)
                            .on_click(cx.listener(move |this, state: &ToggleState, _, cx| {
                                this.set_well(fore, state.selected(), cx)
                            })),
                    )
                    .child(crate::dialog::boxed(editor, cx).w(rems(5.)))
                    .child(
                        ButtonLike::new(("colour-picker", usize::from(fore)))
                            .aria_label(swatch)
                            .disabled(!editable)
                            .tooltip(Tooltip::text(swatch))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_colour(fore, rgb, window, cx)
                            }))
                            .child(
                                div()
                                    .size_4()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .bg(well.colour.map_or(
                                        gpui::transparent_black(),
                                        |[r, g, b]| {
                                            gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
                                        },
                                    )),
                            ),
                    )
            };
            controls = controls
                .child(well("fg", "Foreground", true, &panel.fg, &self.fg, cx))
                .child(well("bg", "Background", false, &panel.bg, &self.bg, cx))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(Label::new("Font").size(LabelSize::Small))
                        .child(Label::new(family).size(LabelSize::Small))
                        .child(
                            Button::new("choose-font", "Choose Font…")
                                .style(ButtonStyle::OutlinedGhost)
                                .disabled(!panel.font_enabled)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.choose_font(window, cx)),
                                ),
                        ),
                )
                .child(Label::new("Font size").size(LabelSize::Small))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .children(FONT_SIZES.iter().enumerate().map(|(index, size)| {
                            Button::new(("size", index), if size.is_empty() { "-" } else { size })
                                .size(ButtonSize::Compact)
                                .toggle_state(panel.size == Some(index))
                                .disabled(!panel.font_enabled)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.set_size(index, cx)),
                                )
                        })),
                )
                .child(
                    h_flex().gap_2().flex_wrap().children(
                        [
                            ("bold", "Bold", FontStyle::Bold, panel.bold),
                            ("italic", "Italic", FontStyle::Italic, panel.italic),
                            (
                                "underline",
                                "Underline",
                                FontStyle::Underline,
                                panel.underline,
                            ),
                        ]
                        .map(|(id, label, which, on)| {
                            Checkbox::new(id, toggle(on))
                                .label(label)
                                .disabled(!panel.font_enabled)
                                .on_click(cx.listener(move |this, state: &ToggleState, _, cx| {
                                    this.set_font_style(which, state.selected(), cx)
                                }))
                        }),
                    ),
                );
            if panel.global_override {
                // `showGlobalOverrideCtrls` (`:1196-1210`): only on the Global override style.
                controls = controls.child(v_flex().gap_1().children(GLOBAL_CHECKS.map(
                    |(attr, label)| {
                        Checkbox::new(attr, toggle(override_value(attr, cx) == "yes"))
                            .label(label)
                            .on_click(cx.listener(move |this, state: &ToggleState, _, cx| {
                                this.set_global_check(attr, state.selected(), cx)
                            }))
                    },
                )));
            }
            if panel.keywords.is_some() {
                controls = controls
                    .child(Label::new("Default keywords").size(LabelSize::Small))
                    .child(
                        crate::dialog::boxed_area(&self.default_keywords, cx)
                            .debug_selector(|| "STYLE-DEFAULT-KEYWORDS".into()),
                    )
                    .child(Label::new("User-defined keywords").size(LabelSize::Small))
                    .child(
                        crate::dialog::boxed_area(&self.keywords, cx)
                            .debug_selector(|| "STYLE-USER-KEYWORDS".into()),
                    );
            }
        }
        if let Some(lexer) = self.session.current_lexer() {
            let lang = self.session.working.lexers[lexer].name.as_str();
            let default = self
                .session
                .langs
                .language(lang)
                .map(|lang| lang.ext.as_str())
                .unwrap_or_default();
            controls = controls
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(Label::new("Default ext.").size(LabelSize::Small))
                        .child(Label::new(default.to_owned()).size(LabelSize::Small)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(Label::new("User ext.").size(LabelSize::Small))
                        .child(crate::dialog::boxed(&self.ext, cx).flex_1().min_w_0()),
                );
        }
        let list = |id, heading, items: Vec<ListItem>| {
            v_flex()
                .w(gpui::relative(0.24))
                .h_full()
                .flex_none()
                .gap_1()
                .child(Label::new(heading).size(LabelSize::Small))
                .child(
                    v_flex()
                        .id(id)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .bg(surface)
                        .children(items),
                )
        };
        controls = controls.children(self.go_to_settings(cx));
        crate::dialog::panel_frame(
            "StyleConfigurator",
            "Style Configurator",
            gpui::size(px(860.), px(520.)),
            window,
            cx,
        )
        .debug_selector(|| "STYLE-CONFIGURATOR".into())
        .opacity(if self.transparent {
            f32::from(self.opacity) / 255.
        } else {
            1.
        })
        .track_focus(&self.focus)
        .on_action(cx.listener(Self::cancel))
        .child(
            h_flex()
                .gap_2()
                .child(Label::new("Theme").size(LabelSize::Small))
                .child(self.theme_selector(window, cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .flex_1()
                .min_h_0()
                .child(list("lexers", "Language", lexers))
                .child(list("styles", "Style", styles))
                .child(
                    v_flex()
                        .id("style-properties")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .child(controls),
                ),
        )
        .child(
            h_flex()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .flex_none()
                .pt_2()
                .border_t_1()
                .border_color(border)
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Checkbox::new("transparency", toggle(self.transparent))
                                .label("Transparency")
                                .on_click(cx.listener(|this, state: &ToggleState, _, cx| {
                                    this.transparent = state.selected();
                                    cx.notify();
                                })),
                        )
                        .when(self.transparent, |row| {
                            row.child(
                                Button::new("less-opaque", "−")
                                    .aria_label("Decrease dialog opacity")
                                    .disabled(self.opacity == 20)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.opacity = (this.opacity - 10).max(20);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Label::new(format!("{}%", u16::from(self.opacity) * 100 / 255))
                                    .size(LabelSize::Small),
                            )
                            .child(
                                Button::new("more-opaque", "+")
                                    .aria_label("Increase dialog opacity")
                                    .disabled(self.opacity == 200)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.opacity = (this.opacity + 10).min(200);
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("cancel", "Cancel")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                        )
                        .child(
                            Button::new("save", "Save & Close")
                                .style(ButtonStyle::Filled)
                                .disabled(!self.can_save(cx))
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use editor::HighlightKey;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use npp_core::formats::{langs::LangType, stylers::StylersFile};
    use workspace::MultiWorkspace;

    use super::*;
    use crate::highlight::tests::{command, documents, file, menu, painted, window_with};
    use crate::themes::Themes;

    fn open(
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) -> Entity<StyleConfigurator> {
        menu(command("IDM_LANGSTYLE_CONFIG_DLG"), window, workspace, cx);
        workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<StyleConfigurator>(cx)
            })
            .expect("the dialog opens")
    }

    #[gpui::test]
    async fn style_configurator_fits_a_compact_window(cx: &mut TestAppContext) {
        let (_folder, path) = file("example.txt", "sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let modal = open(window, &workspace, cx);
        window
            .update(cx, |_, window, cx| {
                modal.update(cx, |dialog, cx| {
                    let cpp = dialog
                        .lexer_names()
                        .iter()
                        .position(|name| name == "C++")
                        .expect("C++ is listed");
                    dialog.select_lexer(cpp, window, cx);
                    let word = dialog
                        .style_names()
                        .iter()
                        .position(|name| name == "INSTRUCTION WORD")
                        .expect("C++ instruction word style");
                    dialog.select_style(word, window, cx);
                });
            })
            .expect("editor window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let viewport = gpui::size(gpui::px(720.), gpui::px(470.));
        cx.simulate_resize(viewport);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let dialog = cx.debug_bounds("STYLE-CONFIGURATOR").expect("style dialog");
        assert!(
            dialog.left() >= gpui::px(0.) && dialog.right() <= viewport.width,
            "{dialog:?}"
        );
        assert!(
            dialog.top() >= gpui::px(0.) && dialog.bottom() <= viewport.height,
            "{dialog:?}"
        );
        for selector in ["STYLE-DEFAULT-KEYWORDS", "STYLE-USER-KEYWORDS"] {
            let field = cx.debug_bounds(selector).expect("keyword field");
            assert!(
                field.size.height >= gpui::px(64.),
                "{selector} should retain room for several lines: {field:?}"
            );
        }
    }

    #[gpui::test]
    async fn native_bold_preserves_inherited_italic_and_underline(cx: &mut TestAppContext) {
        let (_folder, path) = file("styled.cpp", "int value;\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let dialog = open(window, &workspace, cx);
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog.set_font_style(FontStyle::Italic, true, cx);
                    dialog.set_font_style(FontStyle::Underline, true, cx);
                    let cpp = dialog
                        .lexer_names()
                        .iter()
                        .position(|name| name == "C++")
                        .expect("C++ is listed");
                    dialog.select_lexer(cpp, window, cx);
                    let word = dialog
                        .style_names()
                        .iter()
                        .position(|name| name == "INSTRUCTION WORD")
                        .expect("C++ instruction word style");
                    dialog.select_style(word, window, cx);
                    dialog.session.edit(|style| {
                        style.font_name = Some(String::new());
                        style.font_style = -1;
                    });
                    dialog.apply_font_change(
                        FontChange {
                            bold: Some(true),
                            ..Default::default()
                        },
                        cx,
                    );
                    let panel = dialog.session.panel(cx).expect("instruction word controls");
                    assert!(panel.bold && panel.italic && panel.underline);
                });
            })
            .expect("editor window");
    }

    #[gpui::test]
    async fn cancel_restores_zoom_after_preview_hits_font_size_limit(cx: &mut TestAppContext) {
        let (_folder, path) = file("sample.txt", "Sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let size =
            |cx: &mut App| theme_settings::ThemeSettings::get_global(cx).buffer_font_size(cx);
        let original = cx.update(|cx| {
            crate::preferences::set_zoom_steps(-4, cx);
            size(cx)
        });
        let dialog = open(window, &workspace, cx);
        dialog.update(cx, |dialog, cx| dialog.set_size(1, cx));
        assert_eq!(
            cx.update(size),
            theme_settings::clamp_font_size(gpui::px(3.))
        );
        dialog.update(cx, |_, cx| cx.emit(DismissEvent));
        assert_eq!(cx.update(size), original);
    }

    #[gpui::test]
    async fn zooming_while_configurator_open_is_preserved_on_edit(cx: &mut TestAppContext) {
        let (_folder, path) = file("sample.txt", "Sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let size =
            |cx: &mut App| theme_settings::ThemeSettings::get_global(cx).buffer_font_size(cx);
        let dialog = open(window, &workspace, cx);
        cx.update(|cx| crate::preferences::set_zoom_steps(3, cx));
        // Index 8 in FONT_SIZES is "12" pt -> 16 px; with +3 zoom -> 19 px.
        dialog.update(cx, |dialog, cx| dialog.set_size(8, cx));
        assert_eq!(
            cx.update(size),
            gpui::px(19.),
            "zoom changed while configurator is open must not snap back"
        );
    }

    #[gpui::test]
    async fn configurator_displays_resolved_face_name_instead_of_menlo(cx: &mut TestAppContext) {
        let (_folder, path) = file("sample.txt", "Sample\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let dialog = open(window, &workspace, cx);
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog.select_lexer(0, window, cx);
                    let default = dialog
                        .style_names()
                        .iter()
                        .position(|name| name == "Default Style")
                        .expect("Default Style");
                    dialog.select_style(default, window, cx);
                    dialog.session.edit(|style| {
                        style.font_name = Some("'Lilex'".to_owned());
                    });
                    let style = dialog.session.styles().get(dialog.session.style);
                    let shown = dialog.displayed_font_name(style, cx);
                    let installed = theme::FontFamilyCache::global(cx).list_font_families(cx);
                    let expected =
                        crate::themes::resolve_font(Some("'Lilex'"), &installed).display_name;
                    assert_eq!(shown, expected);
                });
            })
            .expect("editor window");
    }

    /// Picks C++'s INSTRUCTION WORD and gives it a colour, a keyword of its own and an extension,
    /// each typed into its box.
    fn edit(
        dialog: &Entity<StyleConfigurator>,
        window: WindowHandle<MultiWorkspace>,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    let cpp = dialog
                        .lexer_names()
                        .iter()
                        .position(|name| name == "C++")
                        .expect("C++ listed");
                    dialog.select_lexer(cpp, window, cx);
                    let word = dialog
                        .style_names()
                        .iter()
                        .position(|name| name == "INSTRUCTION WORD")
                        .expect("a style");
                    dialog.select_style(word, window, cx);
                    for (editor, text) in [
                        (dialog.fg.clone(), "0000AB"),
                        (dialog.keywords.clone(), "mine"),
                        (dialog.ext.clone(), "mine"),
                    ] {
                        editor.update(cx, |editor, cx| editor.set_text(text, window, cx));
                    }
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// EDIT-SEL-4 in the dialog: *Selected text colour*'s foreground well is greyed while
    /// `selectedTextForegroundSingleColor` is off, its default, and enabled while it is on
    /// (`WordStyleDlg.cpp:211-215`, `:1243-1251`).
    #[gpui::test]
    async fn the_selected_text_foreground_follows_its_preference(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.txt", "a\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let dialog = open(window, &workspace, cx);
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog.select_lexer(0, window, cx);
                    let selected = dialog
                        .style_names()
                        .iter()
                        .position(|name| name == "Selected text colour")
                        .expect("a global style");
                    dialog.select_style(selected, window, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
        let enabled = |cx: &mut TestAppContext| {
            dialog.read_with(cx, |dialog, cx| {
                dialog.session.panel(cx).expect("a style").fg.enabled
            })
        };
        assert!(!enabled(cx), "off: greyed");
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "ScintillaPrimaryView",
                Some("selectedTextForegroundSingleColor"),
                "yes",
            );
        });
        assert!(enabled(cx), "on: enabled");
    }

    /// The light styles painted now.
    fn light(cx: &mut TestAppContext) -> Stylers {
        cx.update(|cx| highlight::current(cx).0.light.clone())
    }

    /// STYLE-CONF-4: there is one Style Configurator, as Notepad++ has one `WordStyleDlg`
    /// (`Notepad_plus.h:363`) that the command shows again (`WordStyleDlg.cpp:1372-1384`). The
    /// command with it open, in its window or another, opens no second one and does not close
    /// it, so two dialogs never hold the preview: A's cancel can never undo what B saved.
    #[gpui::test]
    async fn one_configurator_owns_the_preview(cx: &mut TestAppContext) {
        let (folder, path) = file("styled.cpp", "int x;\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let dialog = open(window, &workspace, cx);
        edit(&dialog, window, cx);
        menu(command("IDM_LANGSTYLE_CONFIG_DLG"), window, &workspace, cx);
        let active = workspace.read_with(cx, |workspace, cx| {
            workspace.active_modal::<StyleConfigurator>(cx)
        });
        assert_eq!(active, Some(dialog.clone()), "the same dialog, still open");

        let other = folder.path().join("other.cpp");
        std::fs::write(&other, "int y;\n").expect("write");
        let app_state = workspace.read_with(cx, |workspace, _| workspace.app_state().clone());
        cx.update(|cx| crate::open_in_new_window(vec![other], app_state, cx))
            .await
            .expect("window");
        cx.run_until_parked();
        let second = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a second window");
        assert_ne!(second, window);
        let second_workspace = second
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        menu(
            command("IDM_LANGSTYLE_CONFIG_DLG"),
            second,
            &second_workspace,
            cx,
        );
        assert!(
            second_workspace
                .read_with(cx, |workspace, cx| workspace
                    .active_modal::<StyleConfigurator>(cx))
                .is_none(),
            "no second dialog"
        );
        assert!(
            workspace
                .read_with(cx, |workspace, cx| workspace
                    .active_modal::<StyleConfigurator>(cx))
                .is_some(),
            "the first stays open"
        );
    }

    /// STYLE-CONF-7 (`WordStyleDlg.cpp:432-489`, `:1196-1210`): the Global override style
    /// shows the seven checks; a check sets `config.xml`'s `globalOverride` flag and restyles at
    /// once; Cancel puts the flags back (`restoreGlobalOverrideValues`, `:1419-1423`).
    #[gpui::test]
    async fn the_global_override_checks_set_the_flags(cx: &mut TestAppContext) {
        let (_folder, path) = file("styled.cpp", "int x;\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let dialog = open(window, &workspace, cx);
        let flags = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let config = &cx.global::<crate::preferences::Preferences>().config;
                (
                    config
                        .value("globalOverride", Some("fg"))
                        .map(str::to_owned),
                    highlight::current(cx).0.params.over.fg,
                )
            })
        };
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    let global = dialog
                        .style_names()
                        .iter()
                        .position(|name| name == "Global override")
                        .expect("a Global override style");
                    dialog.select_style(global, window, cx);
                    dialog.set_global_check("fg", true, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(flags(cx), (Some("yes".to_owned()), true));
        dialog.update(cx, |_, cx| cx.emit(DismissEvent));
        cx.run_until_parked();
        assert_eq!(flags(cx), (Some("no".to_owned()), false), "Cancel restores");
    }

    /// STYLE-CONF-6: closing the dialog's window, which removes the window without dismissing
    /// its modal (`multi_workspace.rs:555`), is Cancel: the styles at open come back.
    #[gpui::test]
    async fn closing_the_window_cancels_the_preview(cx: &mut TestAppContext) {
        let (_folder, path) = file("styled.cpp", "int x;\n");
        let (window, workspace, _) = window_with(path, cx).await;
        let before = light(cx);
        let dialog = open(window, &workspace, cx);
        edit(&dialog, window, cx);
        assert!(light(cx) != before, "the edit is previewed");
        drop(dialog);
        window
            .update(cx, |_, window, _| window.remove_window())
            .expect("window");
        cx.run_until_parked();
        assert!(
            light(cx) == before,
            "closing the window restores the styles"
        );
    }

    /// STYLE-CONF-4..6: an edit repaints every view at once; dismissing the dialog restores
    /// the styles and writes nothing; Save & Close writes the user's styles file, which reads
    /// back as the styles painted, and the new extension decides a file's language.
    #[gpui::test]
    async fn configurator_edit_recolours_and_writes(cx: &mut TestAppContext) {
        let text = "int x; return mine;\n";
        let (_folder, path) = file("styled.cpp", text);
        let (window, workspace, editor) = window_with(path.clone(), cx).await;
        cx.update(|cx| {
            *theme::SystemAppearance::global_mut(cx) =
                theme::SystemAppearance(theme::Appearance::Light);
            theme_settings::reload_theme(cx);
        });
        cx.run_until_parked();
        let stylers_xml = cx.update(|cx| cx.global::<Themes>().folder.join("stylers.xml"));
        let seeded = std::fs::read(&stylers_xml).expect("seeded");
        let colour = |cx: &mut TestAppContext| {
            editor.update(cx, |editor, cx| {
                editor
                    .text_highlights(HighlightKey::ConsoleAnsiHighlight(5), cx)
                    .and_then(|(style, _)| style.color)
            })
        };
        let new: gpui::Hsla = gpui::rgb(0x0000AB).into();
        let before = painted(&editor, cx);
        let before_colour = colour(cx);
        assert!(!before.contains(&(14..18, 5)), "mine is no keyword yet");
        assert_ne!(before_colour, Some(new));

        let dialog = open(window, &workspace, cx);
        assert!(
            dialog.read_with(cx, |dialog, cx| !dialog.can_save(cx)),
            "nothing to save"
        );
        edit(&dialog, window, cx);
        assert_eq!(colour(cx), Some(new), "the new colour is painted at once");
        assert!(
            painted(&editor, cx).contains(&(14..18, 5)),
            "mine is a keyword"
        );
        assert!(dialog.read_with(cx, |dialog, cx| dialog.can_save(cx)));
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| workspace.hide_modal(window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(painted(&editor, cx), before, "cancel restores the runs");
        assert_eq!(colour(cx), before_colour, "and the colours");
        assert_eq!(
            std::fs::read(&stylers_xml).expect("file"),
            seeded,
            "nothing written"
        );

        let dialog = open(window, &workspace, cx);
        edit(&dialog, window, cx);
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| dialog.save(window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        assert!(
            workspace
                .read_with(cx, |workspace, cx| workspace
                    .active_modal::<StyleConfigurator>(cx))
                .is_none(),
            "Save & Close closes"
        );
        assert_eq!(colour(cx), Some(new), "saved styles stay painted");
        let written = StylersFile::parse(&std::fs::read(&stylers_xml).expect("file"))
            .expect("parses")
            .stylers;
        let cpp = written.lexer("cpp").expect("cpp");
        assert_eq!(cpp.user_ext, "mine");
        let word = cpp.style("INSTRUCTION WORD").expect("a style");
        assert_eq!(word.fg, Colour::from_attribute("0000AB"));
        assert_eq!(word.keywords, "mine");
        assert_eq!(
            written,
            cx.update(|cx| highlight::current(cx).0.light.clone()),
            "the file reads back as the styles painted"
        );

        let other = path.parent().expect("a folder").join("other.mine");
        std::fs::write(&other, "x\n").expect("write");
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&other, cx))
            .await
            .expect("opened");
        cx.run_until_parked();
        let documents = documents(cx);
        assert_eq!(documents.language(buffer.entity_id()), Some(LangType::Cpp));
    }
}
