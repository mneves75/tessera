//! Settings > Style Configurator... (`IDM_LANGSTYLE_CONFIG_DLG`, M4 ticket 6; chapter
//! `docs/spec/02-formats/stylers.md`, STYLE-CONF-1..7): the styles of the current appearance,
//! edited with a live preview, saved to the user's styles file or restored on cancel
//! (`WinControls/ColourPicker/WordStyleDlg.cpp`). What each control shows and how an edit changes
//! a style is `npp_core::style_config`'s.

use std::path::PathBuf;

use editor::{Editor, EditorEvent};
use gpui::{
    AnyWindowHandle, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, Render, Subscription, WeakEntity, Window,
};
use npp_core::{
    formats::{
        langs::Langs,
        stylers::{Colour, Style, Stylers},
    },
    style_config::{self, FONT_SIZES, FontStyle, Panel},
};
use ui::{
    Button, ButtonSize, ButtonStyle, Checkbox, Label, LabelSize, ListItem, ToggleState, Tooltip,
    prelude::*,
};
use util::ResultExt as _;
use workspace::{DismissDecision, ModalView, Workspace};

use crate::highlight::{self, Defaults};
use crate::themes::{self, Themes};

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
    /// `config.xml`'s `globalOverride` values at open (`prepare2Cancel`, `:1405-1410`).
    override_before: Vec<(&'static str, String)>,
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

/// Sets `globalOverride`'s `attr` and applies it, every view restyled (STYLE-OVR-1).
fn set_override(attr: &str, raw: &str, cx: &mut App) {
    if !cx.has_global::<crate::preferences::Preferences>() {
        return;
    }
    let preferences = cx.global_mut::<crate::preferences::Preferences>();
    if preferences.change("globalOverride", Some(attr), raw) {
        crate::preferences::apply(cx);
    }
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
            override_before: GLOBAL_CHECKS
                .iter()
                .map(|(attr, _)| (*attr, override_value(attr, cx)))
                .collect(),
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
        // `restoreGlobalOverrideValues` (`:363`, `:1419-1423`).
        for (attr, raw) in self.override_before.clone() {
            set_override(attr, &raw, cx);
        }
    }

    /// `IDC_SAVECLOSE_BUTTON` (`:382-415`) and `writeStyles` (`Parameters.cpp:8847-8941`): the
    /// file the styles were read from, patched with them, written atomically; the dark styles
    /// go to the user's `themes/DarkModeDefault.xml` even when they came from the shipped theme.
    /// A file that failed to load is not saved over (Tessera deviation, STYLE-CONF-6).
    fn save(&mut self, cx: &mut App) -> anyhow::Result<PathBuf> {
        let themes = cx.global::<Themes>();
        let path = themes::save_path(themes, self.dark);
        let file = if self.dark {
            &themes.files.dark
        } else {
            &themes.files.light
        };
        let Some(mut file) = file.clone() else {
            anyhow::bail!(
                "“{}” failed to load, so it is not saved over.",
                path.display()
            );
        };
        file.stylers = self.working.clone();
        let Some(root) = &themes.root else {
            anyhow::bail!("{}", themes::Refusal::NoFolder(themes.folder.clone()));
        };
        themes::save_styles(root, &themes.choice, self.dark, &file.to_bytes())?;
        let files = &mut cx.global_mut::<Themes>().files;
        if self.dark {
            files.dark = Some(file);
        } else {
            files.light = Some(file);
        }
        self.before = self.working.clone();
        self.dirty = false;
        Ok(path)
    }
}

/// A text box of the dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Fg,
    Bg,
    Font,
    Ext,
    Keywords,
}

/// The dialog, a workspace modal. Dismissing it any way but Save & Close is Cancel.
pub struct StyleConfigurator {
    focus: FocusHandle,
    session: Session,
    pub(crate) fg: Entity<Editor>,
    pub(crate) bg: Entity<Editor>,
    pub(crate) font: Entity<Editor>,
    pub(crate) ext: Entity<Editor>,
    pub(crate) keywords: Entity<Editor>,
    saved: bool,
    _subscriptions: Vec<Subscription>,
}

/// The open Style Configurator, the one owner of the preview: Notepad++ has a single
/// `WordStyleDlg` (`Notepad_plus.h:363`).
struct Open {
    dialog: WeakEntity<StyleConfigurator>,
    window: AnyWindowHandle,
}

impl Global for Open {}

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
            let editor = cx.new(|cx| Editor::single_line(window, cx));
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
        let font = field(Field::Font, window, cx);
        let ext = field(Field::Ext, window, cx);
        let keywords = field(Field::Keywords, window, cx);
        let mut this = StyleConfigurator {
            focus: cx.focus_handle(),
            session: Session::open(cx),
            fg,
            bg,
            font,
            ext,
            keywords,
            saved: false,
            _subscriptions: subscriptions,
        };
        cx.set_global(Open {
            dialog: cx.entity().downgrade(),
            window: window.window_handle(),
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
            Field::Font => &self.font,
            Field::Ext => &self.ext,
            Field::Keywords => &self.keywords,
        }
    }

    /// The boxes from the selected style (`setVisualFromStyleList`, `:1198-1354`).
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.session.panel(cx);
        let style = self.session.styles().get(self.session.style).cloned();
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
                Field::Font,
                style
                    .as_ref()
                    .and_then(|s| s.font_name.clone())
                    .unwrap_or_default(),
            ),
            (
                Field::Ext,
                self.session.user_ext().unwrap_or_default().to_owned(),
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
            if editor.read(cx).text(cx) != text {
                editor.update(cx, |editor, cx| editor.set_text(text, window, cx));
            }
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
                let on = panel
                    .as_ref()
                    .is_some_and(|p| if fore { p.fg.on } else { p.bg.on });
                match parse_hex(&text) {
                    // A colour typed into an unset well turns it on, as picking one does.
                    Some(colour) => self.session.edit(|style| {
                        let was_set = if fore { style.fg } else { style.bg }.rgb().is_some();
                        style_config::set_colour(style, fore, colour, on || !was_set)
                    }),
                    None => false,
                }
            }
            Field::Font => {
                panel.as_ref().is_some_and(|p| p.font_enabled)
                    && self
                        .session
                        .edit(|style| style_config::set_font_name(style, &text))
            }
            Field::Ext => self.session.set_user_ext(&text),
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
    pub(crate) fn can_save(&self) -> bool {
        self.session.dirty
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

    /// Bold, italic or underline (`:311-327`).
    pub(crate) fn set_font_style(
        &mut self,
        which: FontStyle,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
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
    pub(crate) fn set_global_check(&mut self, attr: &str, checked: bool, cx: &mut Context<Self>) {
        self.session.dirty = true;
        set_override(attr, if checked { "yes" } else { "no" }, cx);
        cx.notify();
    }

    /// A size of the size list (`IDC_FONTSIZE_COMBO`, `:504-508`).
    fn set_size(&mut self, index: usize, cx: &mut Context<Self>) {
        if self
            .session
            .edit(|style| style_config::set_font_size(style, index))
        {
            self.session.apply(cx);
            cx.notify();
        }
    }

    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.session.save(cx) {
            Ok(_) => {
                self.saved = true;
                cx.emit(DismissEvent);
            }
            Err(error) => {
                let answer = window.prompt(
                    gpui::PromptLevel::Critical,
                    "The styles could not be saved.",
                    Some(&error.to_string()),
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
        if !self.saved {
            self.session.restore(cx);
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

/// Six hexadecimal digits, `RRGGBB`, as the colour Notepad++ holds (Tessera: a text box stands in
/// for the colour picker, STYLE-CONF-7).
fn parse_hex(text: &str) -> Option<Colour> {
    let text = text.trim();
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Colour::from_attribute(text))
}

impl EventEmitter<DismissEvent> for StyleConfigurator {}

impl Focusable for StyleConfigurator {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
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
        let mut controls = v_flex().id("style-properties").gap_2();
        if let Some(panel) = &panel {
            let well = |id: &'static str,
                        label: &'static str,
                        fore: bool,
                        well: &style_config::Well,
                        editor: &Entity<Editor>,
                        cx: &mut Context<Self>| {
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
                        div()
                            .size_4()
                            .rounded_sm()
                            .border_1()
                            .border_color(border)
                            .bg(well.colour.map_or(gpui::transparent_black(), |[r, g, b]| {
                                gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
                            })),
                    )
            };
            controls = controls
                .child(well("fg", "Foreground", true, &panel.fg, &self.fg, cx))
                .child(well("bg", "Background", false, &panel.bg, &self.bg, cx))
                .child(
                    h_flex()
                        .gap_2()
                        .child(Label::new("Font").size(LabelSize::Small))
                        .child(crate::dialog::boxed(&self.font, cx).flex_1().min_w_0()),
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
            if let Some(keywords) = &panel.keywords {
                controls = controls
                    .child(
                        Label::new(keywords.default.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(self.keywords.clone());
            }
        }
        if self.session.current_lexer().is_some() {
            controls = controls.child(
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
        crate::dialog::panel_frame(
            "StyleConfigurator",
            "Style Configurator",
            gpui::size(px(860.), px(520.)),
            window,
            cx,
        )
        .debug_selector(|| "STYLE-CONFIGURATOR".into())
        .track_focus(&self.focus)
        .on_action(cx.listener(Self::cancel))
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .flex_1()
                .min_h_0()
                .child(list("lexers", "Language", lexers))
                .child(list("styles", "Style", styles))
                .child(controls.flex_1().min_w_0().h_full().overflow_y_scroll()),
        )
        .child(
            h_flex()
                .justify_end()
                .gap_2()
                .flex_none()
                .pt_2()
                .border_t_1()
                .border_color(border)
                .child(
                    Button::new("cancel", "Cancel")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("save", "Save & Close")
                        .style(ButtonStyle::Filled)
                        .disabled(!self.can_save())
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
        )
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
        open(window, &workspace, cx);
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let viewport = gpui::size(gpui::px(700.), gpui::px(500.));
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
            dialog.read_with(cx, |dialog, _| !dialog.can_save()),
            "nothing to save"
        );
        edit(&dialog, window, cx);
        assert_eq!(colour(cx), Some(new), "the new colour is painted at once");
        assert!(
            painted(&editor, cx).contains(&(14..18, 5)),
            "mine is a keyword"
        );
        assert!(dialog.read_with(cx, |dialog, _| dialog.can_save()));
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
