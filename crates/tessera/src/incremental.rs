//! The incremental search bar (SRCH-INC-1, M3 ticket 10): `FindIncrementDlg`
//! (`FindReplaceDlg.cpp:6432-6765`) as a toolbar item of each pane, below the document unless
//! config.xml's `incrementalSearchBarAtTop` puts it above (`Notepad_plus.cpp:807`). The rules
//! are `npp_core::search::incremental`'s; this is the field, its three check boxes, the status,
//! the red field when nothing is found and the highlight (`SCE_UNIVERSAL_FOUND_STYLE_INC`).

use std::ops::Range;

use editor::{Editor, EditorEvent, HighlightKey, MultiBufferOffset};
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, Subscription,
    WeakEntity, Window, actions,
};
use npp_core::search::incremental::{BarStatus, Event, Found, IncrementalSearch};
use npp_core::search::marks::LAYERS;
use ui::{Checkbox, ToggleState, prelude::*};
use workspace::{
    ItemHandle, Pane, ToolbarItemEvent, ToolbarItemLocation, ToolbarItemView, Workspace,
};

use crate::find::Selections;

actions!(
    incremental_bar,
    [
        /// Return, the Next button and F3 in the bar (`IDC_INCFINDNXTOK`, `IDOK`, `:6542-6563`).
        Next,
        /// Shift+Return, the Previous button and Shift+F3 (`IDC_INCFINDPREVOK`).
        Previous,
        /// Escape (`IDCANCEL`, `:6535-6540`).
        Close,
        /// The ˄/˅ button (`IDC_GOUPDOWN_TOGGLE_BUTTON`, `:6525-6532`): the bar moves to the
        /// other end and the field is written.
        ToggleEnd,
    ]
);

/// The highlight's key, past the six mark layers (`crate::marks`), so neither clears the other.
const HIGHLIGHT: HighlightKey = HighlightKey::HighlightsTreeView(LAYERS);

/// "Incremental highlight all", `bgColor="0080FF"` (`stylers.model.xml:2012`), at the alpha
/// the other indicators are drawn with (`ScintillaEditView.cpp:454-463`).
fn colour() -> Hsla {
    gpui::rgba(0x0080FF64).into()
}

/// `Searching incrementalSearchBarAtTop` (`Notepad_plus.cpp:807`, `:2772`): the bar is in the
/// top rebar when yes and the bottom one otherwise. The panes' toolbars hold only the bar, so the
/// vendored pane's `ToolbarAtBottom` moves them all; it follows the field as it changes.
pub(crate) fn init(cx: &mut App) {
    place(cx);
    cx.observe_global::<crate::preferences::Preferences>(place)
        .detach();
}

fn at_top(cx: &App) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .is_some_and(|preferences| {
            preferences
                .config
                .value("Searching", Some("incrementalSearchBarAtTop"))
                == Some("yes")
        })
}

fn place(cx: &mut App) {
    let bottom = !at_top(cx);
    if bottom == cx.has_global::<workspace::ToolbarAtBottom>() {
        return;
    }
    if bottom {
        cx.set_global(workspace::ToolbarAtBottom);
    } else {
        cx.remove_global::<workspace::ToolbarAtBottom>();
    }
    cx.refresh_windows();
}

fn toggle_end(cx: &mut App) {
    let value = if at_top(cx) { "no" } else { "yes" };
    if cx.has_global::<crate::preferences::Preferences>() {
        gpui::BorrowAppContext::update_global::<crate::preferences::Preferences, _>(
            cx,
            |preferences, _| {
                preferences.change("Searching", Some("incrementalSearchBarAtTop"), value);
            },
        );
    }
}

/// Puts a bar in every pane of `workspace`, the panes made later included.
pub(crate) fn register(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    add_to(workspace.active_pane(), window, cx);
    let handle = cx.entity();
    cx.subscribe_in(
        &handle,
        window,
        |_, _, event: &workspace::Event, window, cx| {
            if let workspace::Event::PaneAdded(pane) = event {
                add_to(pane, window, cx);
            }
        },
    )
    .detach();
}

fn add_to(pane: &Entity<Pane>, window: &mut Window, cx: &mut App) {
    pane.update(cx, |pane, cx| {
        pane.toolbar().update(cx, |toolbar, cx| {
            let bar = cx.new(|cx| IncrementalBar::new(window, cx));
            toolbar.add_item(bar, window, cx);
        });
    });
}

/// Search > Incremental Search (`IDM_SEARCH_FINDINCREMENT`, `NppCommands.cpp:1584-1599`): the
/// selected text, if any, goes into the field, which searches it; the bar shows with the field
/// focused and its text selected (`display`, `:6432-6446`).
pub(crate) fn show(workspace: &Workspace, window: &mut Window, cx: &mut App) {
    let bar = workspace
        .active_pane()
        .read(cx)
        .toolbar()
        .read(cx)
        .item_of_type::<IncrementalBar>();
    if let Some(bar) = bar {
        bar.update(cx, |bar, cx| bar.show(window, cx));
    }
}

/// The boxes as `<FindHistory>` holds them (`WM_INITDIALOG`, `FindReplaceDlg.cpp:6507-6509`).
fn saved_boxes(cx: &App) -> IncrementalSearch {
    let boxes = crate::find_window::incremental(cx);
    IncrementalSearch::new(boxes.match_case, boxes.highlight_all, boxes.count)
}

pub(crate) struct IncrementalBar {
    field: Entity<Editor>,
    focus: FocusHandle,
    model: IncrementalSearch,
    editor: Option<WeakEntity<Editor>>,
    shown: bool,
    status: Option<BarStatus>,
    _field: Subscription,
    /// The active document's edits, which drop the count.
    _edits: Option<Subscription>,
}

impl EventEmitter<ToolbarItemEvent> for IncrementalBar {}

impl Focusable for IncrementalBar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl IncrementalBar {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| Editor::single_line(window, cx));
        let subscription = cx.subscribe_in(&field, window, |bar, _, event, window, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                bar.handle(Event::Typed, window, cx);
            }
        });
        IncrementalBar {
            field,
            focus: cx.focus_handle(),
            model: saved_boxes(cx),
            editor: None,
            shown: false,
            status: None,
            _field: subscription,
            _edits: None,
        }
    }

    fn editor(&self) -> Option<Entity<Editor>> {
        self.editor.as_ref().and_then(WeakEntity::upgrade)
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor() else {
            return;
        };
        let selected = editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let range = editor
                .selections
                .newest::<MultiBufferOffset>(&display)
                .range();
            editor
                .buffer()
                .read(cx)
                .snapshot(cx)
                .text_for_range(range)
                .collect::<String>()
        });
        // Notepad++'s one bar keeps its boxes; each pane's bar here takes them from
        // `<FindHistory>`, which every bar writes on a click.
        let saved = saved_boxes(cx);
        if (saved.match_case, saved.highlight_all, saved.count)
            != (
                self.model.match_case,
                self.model.highlight_all,
                self.model.count,
            )
        {
            self.model = saved;
        }
        self.shown = true;
        cx.emit(ToolbarItemEvent::ChangeLocation(
            ToolbarItemLocation::Secondary,
        ));
        if !selected.is_empty() {
            self.field
                .update(cx, |field, cx| field.set_text(selected, window, cx));
        }
        self.field.update(cx, |field, cx| {
            field.select_all(&editor::actions::SelectAll, window, cx);
        });
        window.focus(&self.field.focus_handle(cx), cx);
        cx.notify();
    }

    /// `event` over the active document; the selection, status and highlight it changes.
    fn handle(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor() else {
            return;
        };
        let text = self.field.read(cx).text(cx);
        let model = &mut self.model;
        let done = crate::find::with_view(&editor, window, cx, |engine, selections| {
            match model.handle(&mut engine.searcher, &text, selections.main(), event) {
                Ok(outcome) => {
                    let highlight = outcome.highlight.map(|runs| {
                        runs.into_iter()
                            .map(|run| engine.view.to_lf(run.start)..engine.view.to_lf(run.end))
                            .collect::<Vec<_>>()
                    });
                    (
                        outcome.selection.map(Selections::one),
                        Some((outcome.status, highlight)),
                    )
                }
                Err(error) => {
                    log::error!("Incremental Search: {error}");
                    (None, None)
                }
            }
        })
        .flatten();
        let Some((status, highlight)) = done else {
            return;
        };
        if let Some(status) = status {
            self.status = Some(status);
        }
        if let Some(runs) = highlight {
            paint(&editor, &runs, cx);
        }
        cx.notify();
    }

    /// `reInitCount` while the bar shows: the counted matches are dropped and the status
    /// empties, so the next search counts again.
    fn reinit_count(&mut self, cx: &mut Context<Self>) {
        if self.shown && self.model.reinit_count() {
            self.status = Some(BarStatus {
                found: Found::Found,
                counted: None,
            });
            cx.notify();
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.close();
        self.status = None;
        self.shown = false;
        if let Some(editor) = self.editor() {
            paint(&editor, &[], cx);
            window.focus(&editor.focus_handle(cx), cx);
        }
        cx.emit(ToolbarItemEvent::ChangeLocation(
            ToolbarItemLocation::Hidden,
        ));
        cx.notify();
    }

    fn check(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        event: fn(bool) -> Event,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bar = cx.entity().downgrade();
        let check = Checkbox::new(id, ToggleState::from(on))
            .label(label)
            .on_click(move |toggled, window, cx| {
                let on = *toggled == ToggleState::Selected;
                bar.update(cx, |bar, cx| {
                    bar.handle(event(on), window, cx);
                    // A click writes the boxes to `<FindHistory>` at once (`:6566-6579`).
                    let model = &bar.model;
                    crate::find_window::set_incremental(
                        npp_core::search::settings::Incremental {
                            match_case: model.match_case,
                            highlight_all: model.highlight_all,
                            count: model.count,
                        },
                        cx,
                    );
                })
                .ok();
            });
        div().debug_selector(move || id.to_owned()).child(check)
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        action: Box<dyn Action>,
    ) -> impl IntoElement {
        let button = Button::new(id, label).on_click(move |_, window, cx| {
            window.dispatch_action(action.boxed_clone(), cx);
        });
        div().debug_selector(move || id.to_owned()).child(button)
    }

    /// The status text, with the user's digit grouping (`commafyInt`).
    pub(crate) fn status_text(&self) -> Option<String> {
        let separator = crate::find_window::grouping_separator();
        self.status
            .map(|status| status.text(|n| npp_core::search::status::commafy(n, &separator)))
    }

    /// Whether the field is red: the last search found nothing (`:6453-6479`).
    pub(crate) fn not_found(&self) -> bool {
        self.status
            .is_some_and(|status| status.found == Found::NotFound)
    }
}

/// Paints `runs` (LF offsets) in the highlight's colour on `editor`; none clears it
/// (`clearIndicator(SCE_UNIVERSAL_FOUND_STYLE_INC)`).
fn paint(editor: &Entity<Editor>, runs: &[Range<usize>], cx: &mut App) {
    editor.update(cx, |editor, cx| {
        if runs.is_empty() {
            editor.clear_background_highlights(HIGHLIGHT, cx);
            return;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let anchors: Vec<_> = runs
            .iter()
            .map(|run| {
                snapshot.anchor_after(MultiBufferOffset(run.start))
                    ..snapshot.anchor_before(MultiBufferOffset(run.end))
            })
            .collect();
        let colour = colour();
        editor.highlight_background(HIGHLIGHT, &anchors, move |_, _| colour, cx);
    });
}

impl ToolbarItemView for IncrementalBar {
    fn set_active_pane_item(
        &mut self,
        item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        let editor = item.and_then(|item| item.act_as::<Editor>(cx));
        if editor.as_ref().map(Entity::entity_id) != self.editor().map(|old| old.entity_id()) {
            self.reinit_count(cx);
            self._edits = editor.as_ref().map(|editor| {
                cx.subscribe(editor, |bar, _, event: &EditorEvent, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        bar.reinit_count(cx);
                    }
                })
            });
        }
        self.editor = editor.map(|editor| editor.downgrade());
        if self.shown && self.editor.is_some() {
            ToolbarItemLocation::Secondary
        } else {
            ToolbarItemLocation::Hidden
        }
    }
}

impl Render for IncrementalBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let red = self.not_found();
        let status = self.status_text().unwrap_or_default();
        let model = self.model.clone();
        h_flex()
            .key_context("IncrementalBar")
            .track_focus(&self.focus)
            .w_full()
            .gap_2()
            // The menu keys of Find Next and Find Previous reach the bar as its own Next and
            // Previous (`FindReplaceDlg.cpp:6552-6563`); every other command goes on to the
            // funnel. A menu click while the field has the focus comes here too (a deviation:
            // Notepad++'s menu commands always go to the main window).
            .on_action(
                cx.listener(|bar, action: &crate::menus::NppCommand, window, cx| {
                    match action.id.name {
                        "IDM_SEARCH_FINDNEXT" => bar.handle(Event::Next, window, cx),
                        "IDM_SEARCH_FINDPREV" => bar.handle(Event::Previous, window, cx),
                        _ => cx.propagate(),
                    }
                }),
            )
            .on_action(cx.listener(|bar, _: &Next, window, cx| bar.handle(Event::Next, window, cx)))
            .on_action(
                cx.listener(|bar, _: &Previous, window, cx| {
                    bar.handle(Event::Previous, window, cx)
                }),
            )
            .on_action(cx.listener(|bar, _: &Close, window, cx| bar.close(window, cx)))
            .on_action(|_: &ToggleEnd, _, cx| toggle_end(cx))
            .child(self.button("incremental-close", "X", Box::new(Close)))
            .child(self.button(
                "incremental-end",
                if at_top(cx) { "˅" } else { "˄" },
                Box::new(ToggleEnd),
            ))
            .child(Label::new("Find:"))
            .child(
                div()
                    .debug_selector(|| "incremental-field".to_owned())
                    .w_64()
                    .px_1()
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .when(red, |this| this.bg(gpui::rgb(0xFF6666)))
                    .child(self.field.clone()),
            )
            .child(self.button("incremental-previous", "<", Box::new(Previous)))
            .child(self.button("incremental-next", ">", Box::new(Next)))
            .child(self.check(
                "incremental-highlight-all",
                "Highlight all",
                model.highlight_all,
                Event::HighlightAll,
                cx,
            ))
            .child(self.check(
                "incremental-match-case",
                "Match case",
                model.match_case,
                Event::MatchCase,
                cx,
            ))
            .child(self.check("incremental-count", "Count", model.count, Event::Count, cx))
            .child(Label::new(status))
    }
}

#[cfg(test)]
impl IncrementalBar {
    /// The field's text.
    pub(crate) fn query(&self, cx: &App) -> String {
        self.field.read(cx).text(cx)
    }

    /// Whether the field has focus.
    pub(crate) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.focus_handle(cx).is_focused(window)
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use npp_core::search::incremental::Event;
    use workspace::{MultiWorkspace, Workspace};

    use super::IncrementalBar;
    use crate::find::tests::{command, open, select, selection, send};

    fn bar(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> Entity<IncrementalBar> {
        cx.read(|cx| {
            workspace
                .read(cx)
                .active_pane()
                .read(cx)
                .toolbar()
                .read(cx)
                .item_of_type::<IncrementalBar>()
        })
        .expect("a bar in the pane")
    }

    fn type_in(
        window: WindowHandle<MultiWorkspace>,
        bar: &Entity<IncrementalBar>,
        text: &str,
        cx: &mut TestAppContext,
    ) {
        let text = text.to_owned();
        window
            .update(cx, |_, window, cx| {
                let field = bar.read(cx).field.clone();
                field.update(cx, |field, cx| field.set_text(text, window, cx));
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// Return, Shift+Return or Escape in the field.
    fn press(window: WindowHandle<MultiWorkspace>, keys: &str, cx: &mut TestAppContext) {
        cx.simulate_keystrokes(window.into(), keys);
        cx.run_until_parked();
    }

    fn handle(
        window: WindowHandle<MultiWorkspace>,
        bar: &Entity<IncrementalBar>,
        event: Event,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                bar.update(cx, |bar, cx| bar.handle(event, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn status(bar: &Entity<IncrementalBar>, cx: &mut TestAppContext) -> Option<String> {
        cx.read(|cx| bar.read(cx).status_text())
    }

    fn shown(bar: &Entity<IncrementalBar>, cx: &mut TestAppContext) -> bool {
        cx.read(|cx| bar.read(cx).shown)
    }

    fn highlighted(
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        cx: &mut TestAppContext,
    ) -> Vec<Range<u32>> {
        let colour = super::colour();
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor
                        .all_text_background_highlights(window, cx)
                        .into_iter()
                        .filter(|(_, painted)| *painted == colour)
                        .map(|(range, _)| range.start.column()..range.end.column())
                        .collect()
                })
            })
            .expect("window")
    }

    /// Search > Incremental Search (`IDM_SEARCH_FINDINCREMENT`, `NppCommands.cpp:1584-1599`)
    /// shows the bar with the selected text in its field. Typing searches from the selection's
    /// start, so the match grows in place (`FirstIncremental`, `FindReplaceDlg.cpp:3036-3048`);
    /// Return finds the next from the start + 1 and Shift+Return the previous, wrapping with
    /// the wrap message (`NextIncremental`, `:3049-3060`; `setFindStatus`, `:6701-6764`). Not
    /// found leaves the selection, says so and turns the field red (`:6453-6479`). Escape hides
    /// the bar (`:6535-6540`).
    #[gpui::test]
    async fn typing_moves_selection(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) = open(b"foo food fool\n", cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
            // config.xml's Count is on by default; this test reads the status without it.
            gpui::BorrowAppContext::update_global::<crate::preferences::Preferences, _>(
                cx,
                |preferences, _| {
                    preferences.change("FindHistory", Some("incrementalCount"), "no");
                },
            );
        });
        let bar = bar(&workspace, cx);
        assert!(!shown(&bar, cx));
        select(window, &editor, 4..8, cx);
        send(window, command("IDM_SEARCH_FINDINCREMENT"), cx);
        assert!(shown(&bar, cx));
        assert_eq!(cx.read(|cx| bar.read(cx).field.read(cx).text(cx)), "food");
        assert_eq!(
            selection(&editor, cx),
            4..8,
            "the selected text is found in place"
        );

        select(window, &editor, 0..0, cx);
        // Nothing selected: the field keeps its text and takes the focus again.
        send(window, command("IDM_SEARCH_FINDINCREMENT"), cx);
        assert_eq!(cx.read(|cx| bar.read(cx).field.read(cx).text(cx)), "food");
        type_in(window, &bar, "f", cx);
        assert_eq!(selection(&editor, cx), 0..1);
        type_in(window, &bar, "fo", cx);
        assert_eq!(selection(&editor, cx), 0..2);
        type_in(window, &bar, "fool", cx);
        assert_eq!(selection(&editor, cx), 9..13);
        type_in(window, &bar, "foo", cx);
        assert_eq!(selection(&editor, cx), 9..12, "from the selection's start");
        press(window, "enter", cx);
        assert_eq!(selection(&editor, cx), 0..3);
        assert_eq!(
            status(&bar, cx).as_deref(),
            Some("Reached end of page, continued from top")
        );
        press(window, "enter", cx);
        assert_eq!(selection(&editor, cx), 4..7);
        assert_eq!(status(&bar, cx).as_deref(), Some(""));
        press(window, "shift-enter", cx);
        assert_eq!(selection(&editor, cx), 0..3);

        type_in(window, &bar, "zz", cx);
        assert_eq!(
            selection(&editor, cx),
            0..3,
            "not found leaves the selection"
        );
        assert_eq!(status(&bar, cx).as_deref(), Some("Phrase not found"));
        assert!(cx.read(|cx| bar.read(cx).not_found()), "the field is red");

        press(window, "escape", cx);
        assert!(!shown(&bar, cx));
        assert_eq!(status(&bar, cx), None);
    }

    /// Highlight all marks the selected text's matches over the whole text, repainted on typing
    /// and on its own toggle (`markSelectedTextInc`, `:6679-6699`); Count shows the found
    /// match's number among all of them (`:6614-6633`). Next keeps the highlight; Escape clears
    /// it (`clearIndicator`, `:6535-6540`).
    #[gpui::test]
    async fn highlight_all_counts(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) = open(b"foo food fool\n", cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
        });
        let bar = bar(&workspace, cx);
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_FINDINCREMENT"), cx);
        handle(window, &bar, Event::Count(true), cx);
        handle(window, &bar, Event::HighlightAll(true), cx);
        type_in(window, &bar, "foo", cx);
        assert_eq!(selection(&editor, cx), 0..3);
        assert_eq!(status(&bar, cx).as_deref(), Some("1/3"));
        assert_eq!(highlighted(window, &editor, cx), [0..3, 4..7, 9..12]);
        press(window, "enter", cx);
        assert_eq!(status(&bar, cx).as_deref(), Some("2/3"));
        assert_eq!(highlighted(window, &editor, cx), [0..3, 4..7, 9..12]);
        handle(window, &bar, Event::HighlightAll(false), cx);
        assert!(highlighted(window, &editor, cx).is_empty());
        handle(window, &bar, Event::HighlightAll(true), cx);
        assert_eq!(highlighted(window, &editor, cx).len(), 3);
        press(window, "escape", cx);
        assert!(highlighted(window, &editor, cx).is_empty());
    }

    /// Count's matches are counted again after an edit to the document
    /// (`NppNotification.cpp:75-80`) and after a switch to another tab
    /// (`Notepad_plus.cpp:7093-7095`): `reInitCount` drops them and empties the status
    /// (`FSResetCount`, `FindReplaceDlg.h:600-606`, `FindReplaceDlg.cpp:6747-6749`).
    #[gpui::test]
    async fn counts_refresh_after_an_edit_or_a_tab_switch(cx: &mut TestAppContext) {
        let (window, workspace, editor, folder) = open(b"foo food fool\n", cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
        });
        let bar = bar(&workspace, cx);
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_FINDINCREMENT"), cx);
        handle(window, &bar, Event::Count(true), cx);
        type_in(window, &bar, "foo", cx);
        assert_eq!(status(&bar, cx).as_deref(), Some("1/3"));

        let buffer = cx
            .read(|cx| editor.read(cx).buffer().read(cx).as_singleton())
            .expect("a buffer");
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "foo ")], None, cx));
        cx.run_until_parked();
        assert_eq!(
            status(&bar, cx).as_deref(),
            Some(""),
            "the edit drops the count"
        );
        press(window, "enter", cx);
        assert_eq!(status(&bar, cx).as_deref(), Some("3/4"), "counted again");

        let other = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("b.txt");
        std::fs::write(&other, b"x\n").expect("write");
        let task = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(other, Default::default(), window, cx)
                })
            })
            .expect("window");
        for _ in 0..400 {
            cx.run_until_parked();
            if task.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        task.await.expect("opened");
        cx.run_until_parked();
        assert_eq!(
            status(&bar, cx).as_deref(),
            Some(""),
            "the tab switch drops it"
        );
    }

    /// F3 and Shift+F3 in the bar are the bar's own Next and Previous, not the menu's Find Next:
    /// the accelerator reaches the bar as `IDM_SEARCH_FINDNEXT` and `FINDPREV`, which it handles
    /// as `IDC_INCFINDNXTOK` and `IDC_INCFINDPREVOK` (`FindReplaceDlg.cpp:6552-6563`). The menu's
    /// Find Next would do nothing here: the Find dialog was never opened (`NppCommands.cpp:1604`).
    #[gpui::test]
    async fn f3_in_the_bar_is_the_bars_next(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) = open(b"foo food fool\n", cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
        });
        let bar = bar(&workspace, cx);
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_FINDINCREMENT"), cx);
        type_in(window, &bar, "foo", cx);
        assert_eq!(selection(&editor, cx), 0..3);
        press(window, "f3", cx);
        assert_eq!(selection(&editor, cx), 4..7, "F3 is the bar's Next");
        press(window, "f3", cx);
        assert_eq!(selection(&editor, cx), 9..12);
        press(window, "shift-f3", cx);
        assert_eq!(
            selection(&editor, cx),
            4..7,
            "Shift+F3 is the bar's Previous"
        );
        assert!(
            cx.update(|cx| crate::find_window::dialog(cx)).is_none(),
            "the Find dialog was not involved"
        );
    }

    /// The boxes start as `<FindHistory>` holds them (`FindReplaceDlg.cpp:6507-6509`) and a
    /// click on one writes it back (`:6566-6579`); the bar sits below the document unless
    /// `incrementalSearchBarAtTop` (`Notepad_plus.cpp:807`), and its ˄/˅ button flips that.
    #[gpui::test]
    async fn the_bar_follows_config_xml(cx: &mut TestAppContext) {
        use gpui::BorrowAppContext as _;
        let (window, workspace, _editor, _folder) = open(b"foo Foo\n", cx).await;
        cx.update(|cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change("FindHistory", Some("incrementalMatchCase"), "yes"));
                assert!(preferences.change("FindHistory", Some("incrementalCount"), "no"));
            })
        });
        send(window, command("IDM_SEARCH_FINDINCREMENT"), cx);
        let bar = bar(&workspace, cx);
        let boxes = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let model = &bar.read(cx).model;
                (model.match_case, model.highlight_all, model.count)
            })
        };
        assert_eq!(boxes(cx), (true, false, false));
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let field = cx.debug_bounds("incremental-field").expect("the field");
        let height = cx.update(|window, _| window.viewport_size().height);
        assert!(
            field.origin.y > height / 2.,
            "below the document: {field:?}"
        );

        let click = |at: gpui::Point<gpui::Pixels>, cx: &mut gpui::VisualTestContext| {
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        let highlight_all = cx
            .debug_bounds("incremental-highlight-all")
            .expect("the box")
            .center();
        click(highlight_all, cx);
        let saved = cx.update(|_, cx| crate::find_window::incremental(cx));
        assert_eq!(
            (saved.match_case, saved.highlight_all, saved.count),
            (true, true, false)
        );

        let end = cx
            .debug_bounds("incremental-end")
            .expect("the button")
            .center();
        click(end, cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let field = cx.debug_bounds("incremental-field").expect("the field");
        assert!(
            field.origin.y < height / 2.,
            "above the document: {field:?}"
        );
        let value = cx.update(|_, cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value("Searching", Some("incrementalSearchBarAtTop"))
                .map(str::to_owned)
        });
        assert_eq!(value.as_deref(), Some("yes"));
    }
}
