//! Macro > Start, Stop and Toggle recording (docs/spec/09-macros-run-tools.md, MACRO-REC-1;
//! docs/specs/m5-commands/macros.md). Notepad++'s three streams arrive from three places: menu
//! commands from the funnel (`menus.rs`), base-layer editor keys from the keystroke observer, and
//! typed text from the pane editors' `InputHandled`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::rc::Rc;

use editor::{Editor, EditorEvent};
use gpui::{
    Action, App, Context, Entity, EntityId, EntityInputHandler as _, Focusable as _, Global,
    Subscription, TaskExt as _, Window,
};
use npp_core::macros::{SCI_REPLACESEL, Step, record_command, record_message};
use npp_core::menu::CommandId;

use crate::dialog;
use workspace::{MultiWorkspace, Workspace};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_MACRO_STARTRECORDINGMACRO",
    "IDM_MACRO_STOPRECORDINGMACRO",
    "IDC_EDIT_TOGGLEMACRORECORDING",
];

/// The commands here whose handler reaches past the editor: whatever the recorded commands touch (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_MACRO_PLAYBACKRECORDEDMACRO",
    "IDM_MACRO_SAVECURRENTMACRO",
    "IDM_MACRO_RUNMULTIMACRODLG",
];

#[derive(Default)]
enum RecorderPhase {
    #[default]
    Idle,
    Recording {
        /// Deferred `InputHandled` commits queued until end-of-frame or flushed before a keystroke,
        /// command, or Stop Recording so rapid typing never drops or reorders steps.
        pending_inputs: Vec<PendingInput>,
    },
    Playing {
        /// Playbacks started and not yet ended: prevents concurrent re-entrant playback and
        /// simultaneous recording, and lets tests wait for completion.
        depth: NonZeroUsize,
    },
}

/// Notepad++'s `_recordingMacro` and `_macro`: one current macro for the app.
#[derive(Default)]
struct Recorder {
    phase: RecorderPhase,
    steps: Vec<Step>,
    /// Why the current recording cannot be played back, when it cannot.
    refused: Option<&'static str>,
    /// `_recordingSaved`: the current recording is in `shortcuts.xml` (`NppCommands.cpp:1500-1509`).
    saved: bool,
}

struct PendingInput {
    editor: gpui::WeakEntity<Editor>,
    text: String,
    range: Option<Range<isize>>,
    before: text::BufferSnapshot,
    carets: Vec<isize>,
    watch: Rc<RefCell<Watch>>,
}

/// Marks the current recording as one playback refuses, saying why.
fn refuse(cx: &mut App, reason: &'static str) {
    if cx.has_global::<Recorder>() {
        cx.global_mut::<Recorder>().refused.get_or_insert(reason);
    }
}

impl Global for Recorder {}

pub(crate) fn recording(cx: &App) -> bool {
    cx.try_global::<Recorder>()
        .is_some_and(|recorder| matches!(recorder.phase, RecorderPhase::Recording { .. }))
}

#[cfg(test)]
fn playing(cx: &App) -> bool {
    cx.try_global::<Recorder>()
        .is_some_and(|recorder| matches!(recorder.phase, RecorderPhase::Playing { .. }))
}

/// Whether the current recording was saved; Save Current Recorded Macro is greyed then.
pub(crate) fn macro_saved(cx: &App) -> bool {
    cx.try_global::<Recorder>()
        .is_some_and(|recorder| recorder.saved)
}

/// The current macro's steps.
pub(crate) fn recorded(cx: &App) -> Vec<Step> {
    cx.try_global::<Recorder>()
        .map(|recorder| recorder.steps.clone())
        .unwrap_or_default()
}
/// Performs `name`; Playback is done when its steps are, the others when they return.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        "IDM_MACRO_PLAYBACKRECORDEDMACRO" => play(workspace, window, cx),
        "IDM_MACRO_SAVECURRENTMACRO" => {
            save_current(workspace, window, cx);
            super::done()
        }
        "IDM_MACRO_RUNMULTIMACRODLG" => {
            // Nothing while recording (`NppCommands.cpp:1483-1498`).
            if !recording(cx) {
                let weak = cx.entity().downgrade();
                dialog::open(workspace, window, cx, move |window, cx| {
                    RunMacroDialog::new(weak, window, cx)
                });
            }
            super::done()
        }
        _ => {
            perform(name, window, cx);
            super::done()
        }
    }
}

/// The three commands are one case: each stops a recording, or clears the macro and starts one
/// (`NppCommands.cpp:1444-1474`). Ignored while a macro is playing back.
fn perform(_name: &str, window: &mut Window, cx: &mut Context<Workspace>) {
    match cx.default_global::<Recorder>().phase {
        RecorderPhase::Recording { .. } => {
            flush_pending_inputs(window, cx);
            cx.default_global::<Recorder>().phase = RecorderPhase::Idle;
            crate::menus::refresh(cx);
        }
        RecorderPhase::Idle => {
            let recorder = cx.default_global::<Recorder>();
            recorder.steps.clear();
            recorder.refused = None;
            recorder.saved = false;
            recorder.phase = RecorderPhase::Recording {
                pending_inputs: Vec::new(),
            };
            crate::menus::refresh(cx);
        }
        RecorderPhase::Playing { .. } => {}
    }
}

/// Only messages whose actions match Scintilla remain here. Selection-sensitive text
/// operations and vertical moves run on the pure model; other view-dependent movements refuse
/// the whole macro.
fn editor_action(name: &str) -> Option<Box<dyn Action>> {
    use editor::actions as a;
    Some(match name {
        "SCI_NEWLINE" => Box::new(a::Newline),
        "SCI_COPYALLOWLINE" => Box::new(a::Copy),
        "SCI_PASTE" => Box::new(a::Paste),
        "SCI_MOVESELECTEDLINESUP" => Box::new(a::MoveLineUp),
        "SCI_MOVESELECTEDLINESDOWN" => Box::new(a::MoveLineDown),
        // Cosmetic, and only from a file: playing them changes nothing Tessera shows.
        _ => return None,
    })
}

fn message_name(message: u32) -> &'static str {
    npp_core::macros::MACROABLE_NUMERIC
        .iter()
        .chain(npp_core::macros::MACROABLE_TEXT)
        .find(|m| m.value == message)
        .map_or("an unknown message", |m| m.name)
}

/// Scintilla's lastXChosen as a display column, while it is remembered: the editor, its buffer's
/// edit count and the selections the last vertical move left, then the column. Any edit or
/// selection change since makes it stale, as SetLastXChosen would have run
/// (`S/Editor.cxx:949-952`); so does any other modelled move (`play_model`).
#[derive(Default)]
struct LastX(Option<(EntityId, usize, npp_core::macros::model::Selections, usize)>);

impl Global for LastX {}

/// SetLastXChosen: the next vertical move starts from the main caret's column.
fn forget_last_x(cx: &mut App) {
    cx.default_global::<LastX>().0 = None;
}

/// The editor's selections in Scintilla's terms: creation order, main last. Native column
/// selections use HorizontalRange goals (Z/editor/src/selections_collection.rs:419-457), unlike
/// independently added carets.
fn scintilla_selections(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> npp_core::macros::model::Selections {
    use editor::MultiBufferOffset;
    use language::SelectionGoal;
    let snapshot = editor.display_snapshot(cx);
    let mut all = editor.selections.all::<MultiBufferOffset>(&snapshot);
    all.sort_by_key(|s| s.id);
    npp_core::macros::model::Selections {
        main: all.len() - 1,
        ranges: all
            .iter()
            .map(|s| {
                if s.reversed {
                    (s.end.0, s.start.0)
                } else {
                    (s.start.0, s.end.0)
                }
            })
            .collect(),
        rectangle: all
            .iter()
            .all(|s| matches!(s.goal, SelectionGoal::HorizontalRange { .. })),
    }
}

fn edit_count(editor: &Editor, cx: &App) -> usize {
    editor.buffer().read(cx).snapshot(cx).edit_count()
}

/// The whole rows `editor` shows, or why it cannot play `name`, which needs a view where display
/// lines are document lines (`npp_core::macros::needs_unwrapped_view`). The rows count only for
/// a page; Zed knows them once the editor has been laid out (Z/editor/src/element.rs:8649).
fn unwrapped_view(
    name: &str,
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Result<usize, String> {
    use editor::MultiBufferOffset;
    if !matches!(editor.soft_wrap_mode(cx), editor::SoftWrap::None) {
        return Err(format!(
            "{name}: word wrap is on, so a display line is not a document line"
        ));
    }
    let snapshot = editor.display_snapshot(cx);
    let len = snapshot.buffer_snapshot().len();
    if snapshot
        .folds_in_range(MultiBufferOffset(0)..len)
        .next()
        .is_some()
    {
        return Err(format!(
            "{name}: lines are folded, and Scintilla moves over visible lines"
        ));
    }
    if !name.starts_with("SCI_PAGE") {
        return Ok(0);
    }
    editor
        .visible_line_count()
        .map(|rows| rows.floor() as usize)
        .ok_or_else(|| format!("{name}: the view's rows are not known yet"))
}

/// Apply sequential model edits without opening/finalizing a transaction: playback owns the
/// batch and its undo boundary.
pub(crate) fn play_model(
    name: &str,
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> anyhow::Result<()> {
    use editor::MultiBufferOffset;
    use language::SelectionGoal;
    use npp_core::macros::model;

    editor.update(cx, |editor, cx| {
        let selections = scintilla_selections(editor, cx);
        let lines_on_screen = if npp_core::macros::needs_unwrapped_view(name) {
            unwrapped_view(name, editor, cx).map_err(anyhow::Error::msg)?
        } else {
            0
        };
        let id = cx.entity_id();
        let edits = edit_count(editor, cx);
        let remembered = cx
            .try_global::<LastX>()
            .and_then(|last| last.0.as_ref())
            .filter(|(editor_id, at, kept, _)| {
                *editor_id == id && *at == edits && *kept == selections
            })
            .map(|(.., column)| *column);
        let buffer = editor
            .buffer()
            .read(cx)
            .as_singleton()
            .ok_or_else(|| anyhow::anyhow!("Scintilla macro model needs a single document"))?;
        let settings =
            language::language_settings::LanguageSettings::for_buffer(buffer.read(cx), cx);
        let options = model::Options {
            tab_width: settings.tab_size.get() as usize,
            use_tabs: settings.hard_tabs,
            words: crate::preferences::word_chars(cx),
            ..Default::default()
        };
        let text = editor.text(cx);
        // Copied from the view Scintilla holds, each break its own bytes, as the selection hash
        // reads it (`super::document_view`); only the separator is the EOL mode.
        let copied = model::CLIPBOARD
            .contains(&name)
            .then(|| {
                let (.., view, to_view) = super::document_view(&buffer, cx);
                let in_view = model::Selections {
                    ranges: selections
                        .ranges
                        .iter()
                        .map(|&(anchor, caret)| (to_view(anchor), to_view(caret)))
                        .collect(),
                    main: selections.main,
                    rectangle: selections.rectangle,
                };
                model::copied(&view, &in_view, super::document_eol(&buffer, cx))
            })
            .flatten();
        let (change, column) = if model::VERTICAL.contains(&name) {
            let (change, column) = model::vertical(
                name,
                &text,
                selections,
                options.tab_width,
                remembered,
                lines_on_screen,
            )
            .map_err(anyhow::Error::msg)?;
            (change, Some(column))
        } else {
            let plain = npp_core::macros::UNWRAPPED
                .iter()
                .find(|(wrap, _)| *wrap == name)
                .map_or(name, |(_, plain)| plain);
            let change =
                model::apply(plain, &text, selections, options).map_err(anyhow::Error::msg)?;
            // Cancel, LineDelete, Copy and SelectAll leave lastXChosen alone
            // (`S/Editor.cxx:4061-4069`, 4147-4149, 6321-6323, 6955-6957).
            let keeps = matches!(
                name,
                "SCI_CANCEL" | "SCI_LINEDELETE" | "SCI_COPY" | "SCI_SELECTALL"
            );
            (change, remembered.filter(|_| keeps))
        };
        // Zed absorbs an empty caret touching a selected range and merges overlaps
        // (selections_collection.rs:1398). Stop before applying this step instead of
        // silently giving the following Cancel/delete a different selection.
        let mut ordered: Vec<_> = change
            .selections
            .ranges
            .iter()
            .map(|&(a, c)| (a.min(c), a.max(c)))
            .collect();
        ordered.sort_unstable();
        if ordered.windows(2).any(|pair| {
            let [(a, b), (c, d)] = pair else {
                unreachable!()
            };
            c < b || a == c || ((a == b || c == d) && b == c)
        }) {
            anyhow::bail!(
                "Scintilla selection state cannot be represented: Zed would merge its ranges"
            );
        }
        // Cut checks read-only before it copies (`S/Editor.cxx:2338-2344`); Copy never edits.
        if (!change.edits.is_empty() || name == "SCI_CUT") && editor.read_only(cx) {
            // The message still calls SetLastXChosen when it is one that does (:6316-6318).
            if column.is_none() {
                forget_last_x(cx);
            }
            return Ok(());
        }
        if let Some(copied) = copied {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied));
        }
        for (range, text) in change.edits {
            editor.buffer().update(cx, |buffer, cx| {
                buffer.edit(
                    [(
                        MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                        text,
                    )],
                    None,
                    cx,
                );
            });
        }
        let mut ranges = change.selections.ranges;
        let main = ranges.remove(change.selections.main);
        ranges.push(main);
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select_ranges(
                ranges
                    .into_iter()
                    .map(|(a, c)| MultiBufferOffset(a)..MultiBufferOffset(c)),
            );
            if change.selections.rectangle {
                s.move_with(&mut |_, selection| {
                    selection.goal = SelectionGoal::HorizontalRange {
                        start: 0.0,
                        end: 0.0,
                    }
                });
            }
        });
        let last = column.map(|column| {
            (
                id,
                edit_count(editor, cx),
                scintilla_selections(editor, cx),
                column,
            )
        });
        cx.default_global::<LastX>().0 = last;
        Ok(())
    })
}

/// The playback steps of `steps`, or why the macro is refused, naming the step. Steps
/// `isMacroable` rejects are skipped, as Notepad++ skips them (`shortcut.cpp:1069-1070`).
pub(crate) fn playable(steps: &[Step]) -> Result<Vec<crate::playback::Step>, String> {
    use crate::playback::Step as Play;
    use npp_core::macros::{Verdict, verdict};
    let mut out = Vec::new();
    for step in steps {
        match verdict(step) {
            Verdict::Skip => continue,
            Verdict::Refuse(reason) => {
                let name = match step {
                    Step::Message { message, .. } | Step::Text { message, .. } => {
                        message_name(*message)
                    }
                    _ => "a Find/Replace step",
                };
                return Err(format!("{name}: {reason}"));
            }
            Verdict::Play(_) => {}
        }
        // ReplaceSel, NewLine and Paste call SetLastXChosen whatever they change
        // (`S/Editor.cxx:6485-6491`, 3365, 6361-6365), so the reset does not wait on a
        // changed text or selection. Tessera's model steps reset in `play_model`.
        if let Step::Message { message, .. } | Step::Text { message, .. } = step
            && matches!(
                message_name(*message),
                "SCI_REPLACESEL" | "SCI_NEWLINE" | "SCI_PASTE"
            )
        {
            out.push(Play::App(Box::new(forget_last_x)));
        }
        out.push(match step {
            Step::Text { message, text, .. } if *message == SCI_REPLACESEL => {
                Play::Editor(Box::new(editor::actions::HandleInput(text.clone())))
            }
            Step::Command(value) => match command_id(*value) {
                Some(id) => command_step(id)?,
                None => return Err(format!("command {value} is not a Notepad++ command")),
            },
            Step::Message { message, .. } | Step::Text { message, .. } => {
                let name = message_name(*message);
                match name {
                    "SCI_SETCARETLINEBACKALPHA" | "SCI_SETVIRTUALSPACEOPTIONS" => continue,
                    name if npp_core::macros::model::DELETES.contains(&name)
                        || npp_core::macros::model::MOVES.contains(&name)
                        || npp_core::macros::model::CLIPBOARD.contains(&name)
                        || npp_core::macros::needs_unwrapped_view(name)
                        || matches!(name, "SCI_TAB" | "SCI_BACKTAB" | "SCI_CANCEL") =>
                    {
                        Play::Model(Box::new(move |editor, window, cx| {
                            play_model(name, editor, window, cx)
                        }))
                    }
                    // Zed's action would change other text; Tessera performs Notepad++'s model.
                    name if super::edit::MODELLED.contains(&name) => {
                        Play::Model(Box::new(move |editor, window, cx| {
                            // DelWordOrLine resets lastXChosen, even deleting nothing (:3923).
                            forget_last_x(cx);
                            super::edit::play_message(name, editor, window, cx);
                            Ok(())
                        }))
                    }
                    _ => match editor_action(name) {
                        Some(action) => Play::Editor(action),
                        None => return Err(format!("{name}: not mapped yet")),
                    },
                }
            }
            Step::SavedSearch { .. } => unreachable!("refused above"),
        });
    }
    Ok(out)
}

/// Zed-performed recordable commands whose action has done its effect when it returns: editor
/// actions on the active view and pane actions, each handler read at the pinned tag (for example
/// `pane.rs` `activate_item`, `editor/src/selection.rs`
/// `find_next_match`, `editor/src/items.rs:924-936`).
const IMMEDIATE: &[&str] = &[
    "IDM_EDIT_UNDO",
    "IDM_EDIT_REDO",
    "IDM_EDIT_DELETE",
    "IDM_EDIT_SELECTALL",
    "IDM_EDIT_TOGGLEREADONLY",
    "IDM_EDIT_FULLPATHTOCLIP",
    "IDM_EDIT_FILENAMETOCLIP",
    "IDM_EDIT_MULTISELECTUNDO",
    "IDM_SEARCH_TOGGLE_BOOKMARK",
    "IDM_SEARCH_NEXT_BOOKMARK",
    "IDM_SEARCH_PREV_BOOKMARK",
    "IDM_VIEW_WRAP",
    "IDM_VIEW_FOLDALL",
    "IDM_VIEW_UNFOLDALL",
    "IDM_VIEW_FOLD_1",
    "IDM_VIEW_FOLD_2",
    "IDM_VIEW_FOLD_3",
    "IDM_VIEW_FOLD_4",
    "IDM_VIEW_FOLD_5",
    "IDM_VIEW_FOLD_6",
    "IDM_VIEW_FOLD_7",
    "IDM_VIEW_FOLD_8",
    "IDM_VIEW_TAB1",
    "IDM_VIEW_TAB2",
    "IDM_VIEW_TAB3",
    "IDM_VIEW_TAB4",
    "IDM_VIEW_TAB5",
    "IDM_VIEW_TAB6",
    "IDM_VIEW_TAB7",
    "IDM_VIEW_TAB8",
    "IDM_VIEW_TAB9",
    "IDM_VIEW_TAB_NEXT",
    "IDM_VIEW_TAB_PREV",
    "IDM_VIEW_TAB_MOVEFORWARD",
    "IDM_VIEW_TAB_MOVEBACKWARD",
];

/// Zed-performed recordable commands that leave work in a task Zed does not return, and why.
/// Playback refuses a macro holding one.
const DETACHED: &[(&str, &str)] = &[
    ("IDM_FILE_CLOSEALL", CLOSES_IN_A_TASK),
    ("IDM_FILE_CLOSEALL_BUT_CURRENT", CLOSES_IN_A_TASK),
    ("IDM_FILE_CLOSEALL_BUT_PINNED", CLOSES_IN_A_TASK),
    ("IDM_FILE_CLOSEALL_TOLEFT", CLOSES_IN_A_TASK),
    ("IDM_FILE_CLOSEALL_TORIGHT", CLOSES_IN_A_TASK),
    ("IDM_FILE_CLOSEALL_UNCHANGED", CLOSES_IN_A_TASK),
];
const CLOSES_IN_A_TASK: &str =
    "closes documents in a task Zed does not return, so playback cannot wait for it";

/// A recorded command as a playback step, or why the macro is refused. Each step's effect is
/// done before the next step runs: a command Zed performs is immediate, awaited through a Zed
/// call that returns its task, or refused; a command Tessera performs returns its completion
/// (`commands::Done`).
fn command_step(id: CommandId) -> Result<crate::playback::Step, String> {
    use crate::playback::Step as Play;
    Ok(match id.name {
        "IDM_FILE_SAVE" => Play::save(),
        "IDM_FILE_CLOSE" => Play::close(),
        "IDM_FILE_NEW" => Play::new_document(),
        "IDM_FILE_SAVEALL" => Play::Command(Box::new(crate::menus::saving_all)),
        name if let Some((_, reason)) = DETACHED.iter().find(|(n, _)| *n == name) => {
            return Err(format!("{name} {reason}"));
        }
        name if IMMEDIATE.contains(&name) => {
            let (action, _) = crate::menus::zed_action(name)
                .ok_or_else(|| format!("{name}: no Zed action performs it"))?;
            if action.name().starts_with("editor::") {
                Play::Editor(action)
            } else {
                Play::Workspace(action)
            }
        }
        name if !crate::menus::zed_performs(name) && crate::menus::performs_own(id) => {
            Play::Command(Box::new(move |workspace, window, cx| {
                crate::menus::perform_own(workspace, id, window, cx)
            }))
        }
        name if crate::menus::zed_performs(name) => {
            return Err(format!("{name}: playback does not know when it is done"));
        }
        name => return Err(format!("{name}: Tessera does not perform it yet")),
    })
}

fn command_id(value: u32) -> Option<CommandId> {
    npp_core::shortcuts::RECORDABLE_COMMANDS
        .iter()
        .copied()
        .find(|id| id.value == value)
}

/// Playback: nothing while recording (`NppCommands.cpp:1476-1481`). A refused macro says why,
/// and no step runs.
fn play(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if recording(cx) {
        return super::done();
    }
    let refused = cx
        .try_global::<Recorder>()
        .and_then(|recorder| recorder.refused);
    let steps = recorded(cx);
    play_steps(steps, refused, Times::Count(1), workspace, window, cx)
}

/// How often Run a Macro Multiple Times plays (`RunMacroDlg::isMulti`, `getTimes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Times {
    Count(usize),
    /// "Run until the end of file" (MACRO-MULTI-1).
    UntilEof,
}

/// The active editor's line count and caret line, as Scintilla counts them
/// (`SCI_GETLINECOUNT`, `getCurrentLineNumber`).
fn lines_and_caret(workspace: &Workspace, cx: &mut App) -> Option<(usize, usize)> {
    let editor = workspace.active_item_as::<Editor>(cx)?;
    Some(editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let lines = display.buffer_snapshot().max_point().row as usize + 1;
        let caret = editor.selections.newest::<text::Point>(&display).head().row as usize;
        (lines, caret)
    }))
}

fn leave_playing(cx: &mut App) {
    if !cx.has_global::<Recorder>() {
        return;
    }
    let recorder = cx.global_mut::<Recorder>();
    if let RecorderPhase::Playing { depth } = recorder.phase {
        recorder.phase = match NonZeroUsize::new(depth.get() - 1) {
            Some(next) => RecorderPhase::Playing { depth: next },
            None => RecorderPhase::Idle,
        };
    }
}

struct PlaybackGuard {
    app: gpui::AsyncApp,
    finished: bool,
}

impl PlaybackGuard {
    fn enter(cx: &mut App) -> Option<Self> {
        let recorder = cx.default_global::<Recorder>();
        if !matches!(recorder.phase, RecorderPhase::Idle) {
            return None;
        }
        recorder.phase = RecorderPhase::Playing {
            depth: NonZeroUsize::MIN,
        };
        Some(Self {
            app: cx.to_async(),
            finished: false,
        })
    }

    fn finish(&mut self, cx: &mut App) {
        if self.finished {
            return;
        }
        self.finished = true;
        leave_playing(cx);
    }
}

impl Drop for PlaybackGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.app
            .spawn(async move |cx| {
                cx.update(leave_playing);
            })
            .detach();
    }
}

/// Plays `steps` `times` (`macroPlayback`, `NppCommands.cpp:83-153`; `WM_MACRODLGRUNMACRO`,
/// `NppBigSwitch.cpp:1683-1818`), every run inside one undo step per document, refused whole
/// before any step when it holds a step Tessera cannot play. Done when the last run is.
fn play_steps(
    steps: Vec<Step>,
    refused: Option<&'static str>,
    times: Times,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if !cx
        .try_global::<Recorder>()
        .is_none_or(|r| matches!(r.phase, RecorderPhase::Idle))
    {
        return super::done();
    }
    let playable = refused
        .map_or_else(|| playable(&steps), |reason| Err(reason.to_string()))
        .and_then(|playable| {
            // A move that needs an unwrapped view refuses the macro before its first step when
            // the active editor wraps; one that meets a wrapped view later stops there.
            let editor = workspace.active_item_as::<Editor>(cx);
            for step in &steps {
                if let Step::Message { message, .. } = step
                    && let name = message_name(*message)
                    && npp_core::macros::needs_unwrapped_view(name)
                    && let Some(editor) = &editor
                {
                    editor.update(cx, |editor, cx| unwrapped_view(name, editor, cx))?;
                }
            }
            Ok(playable)
        });
    let first = match playable {
        Err(reason) => {
            let detail = format!("This macro cannot be played. {reason}.");
            let answer = window.prompt(
                gpui::PromptLevel::Warning,
                "Playback",
                Some(&detail),
                &["OK"],
                cx,
            );
            cx.background_executor().spawn(answer).detach();
            return super::done();
        }
        Ok(first) => first,
    };
    let Some(mut play_guard) = PlaybackGuard::enter(cx) else {
        return super::done();
    };
    let app = cx.to_async();
    let mut first = Some(first);
    let mut runs = 0usize;
    let mut eof: Option<npp_core::macros::UntilEof> = None;
    cx.spawn_in(window, async move |weak, cx| {
        let workspace = weak.clone();
        let played = crate::playback::play_runs(
            |cx| {
                let state =
                    workspace.update_in(cx, |workspace, _, cx| lines_and_caret(workspace, cx))?;
                let again = match times {
                    Times::Count(count) => runs < count,
                    Times::UntilEof => match (&mut eof, state) {
                        (_, None) => runs == 0,
                        (None, Some((count, line))) => {
                            eof = Some(npp_core::macros::UntilEof::new(count, line));
                            true
                        }
                        (Some(eof), Some((count, line))) => eof.again(count, line),
                    },
                };
                if !again {
                    return Ok(None);
                }
                runs += 1;
                // Each run's steps are built again: a step runs once.
                match first.take() {
                    Some(steps) => Ok(Some(steps)),
                    None => self::playable(&steps).map(Some).map_err(anyhow::Error::msg),
                }
            },
            weak,
            cx,
        )
        .await;
        app.update(|cx| play_guard.finish(cx));
        played
    })
}

/// A saved macro (`ID_MACRO + index`, `NppCommands.cpp:4380-4386`), once `shortcuts.xml` is
/// trusted (SHORT-TRUST-1).
pub(crate) fn play_saved_macro(
    index: usize,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    crate::user_shortcuts::guarded(window, cx, move |trusted, workspace, window, cx| {
        let Some(saved) = trusted.macros.into_iter().nth(index) else {
            return super::done();
        };
        let steps = saved
            .steps
            .iter()
            .map(npp_core::macros::from_file)
            .collect();
        play_steps(steps, None, Times::Count(1), workspace, window, cx)
    })
}

/// Macro › Save Current Recorded Macro... (`NppCommands.cpp:1500-1509`; `addCurrentMacro`,
/// `Notepad_plus.cpp:5952-5991`): a name and a key, then the macro is appended to
/// `shortcuts.xml`'s macros with id `ID_MACRO + n`, listed in the Macro menu and bound
/// (MACRO-SAVE-1). Greyed with no macro, while recording, or once saved.
fn save_current(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let steps = recorded(cx);
    if steps.is_empty() || recording(cx) || macro_saved(cx) {
        return;
    }
    crate::shortcut_mapper::ShortcutDialog::open(
        workspace,
        window,
        cx,
        crate::shortcut_mapper::Edit {
            title: "Save macro".to_string(),
            name: Some(String::new()),
            keys: vec![npp_core::shortcut_mapper::NO_KEY],
            tab: npp_core::keys::Tab::Macros,
            index: None,
        },
        Box::new(move |name, keys, _, window, cx| {
            crate::user_shortcuts::change(
                move |file| {
                    file.macros.push(npp_core::formats::shortcuts::Macro {
                        name: name.unwrap_or_default(),
                        key: keys[0],
                        folder: String::new(),
                        steps: steps.iter().map(npp_core::macros::to_file).collect(),
                    })
                },
                |_, _, cx| {
                    cx.default_global::<Recorder>().saved = true;
                    crate::menus::refresh(cx);
                },
                window,
                cx,
            )
        }),
    );
}

/// Replaces the current macro, for tests.
#[cfg(test)]
pub(crate) fn set_macro(steps: Vec<Step>, cx: &mut App) {
    let recorder = cx.default_global::<Recorder>();
    recorder.steps = steps;
    recorder.refused = None;
}

fn record(cx: &mut App, f: impl FnOnce(&mut Vec<Step>)) {
    if recording(cx) {
        f(&mut cx.global_mut::<Recorder>().steps);
    }
}

/// The active pane editor of the window, when it holds focus; the search bar, pickers and prompts
/// are not pane editors (MACRO-REC-1).
pub(crate) fn focused_pane_editor(
    workspace: &Workspace,
    window: &Window,
    cx: &App,
) -> Option<Entity<Editor>> {
    workspace
        .active_item_as::<Editor>(cx)
        .filter(|editor| editor.focus_handle(cx).contains_focused(window, cx))
}

/// The editor's document's EOL mode ([`super::document_eol`]).
fn document_eol(editor: &Entity<Editor>, cx: &App) -> &'static str {
    editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .map_or("\n", |buffer| super::document_eol(&buffer, cx))
}

/// Before the funnel performs `id`: Cut, Copy, Paste and Move Line Up/Down record the Scintilla
/// messages they send when the editor has focus, since Notepad++ records them instead of the
/// command (`npp_core::macros::command_messages`). Returns whether the command itself may be
/// recorded after it runs: a Zed-performed one acts on the focused field, so it is recorded only
/// when that is the pane editor (Select All in the search bar selects the query).
pub(crate) fn before_command(
    id: CommandId,
    workspace: &Workspace,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if !recording(cx) {
        return false;
    }
    flush_pending_inputs(window, cx);
    let Some(editor) = focused_pane_editor(workspace, window, cx) else {
        return crate::menus::zed_action(id.name).is_none();
    };
    let has_selection = editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        editor
            .selections
            .all::<editor::MultiBufferOffset>(&snapshot)
            .iter()
            .any(|selection| selection.start != selection.end)
    });
    let steps = npp_core::macros::command_messages(id.name, has_selection);
    record(cx, |recorded| recorded.extend(steps));
    true
}

/// After the funnel performed `id`: a recordable command becomes a type-2 step
/// (`NppCommands.cpp:4418-4644`).
pub(crate) fn after_command(id: CommandId, cx: &mut App) {
    record(cx, |recorded| {
        record_command(recorded, id.value);
    });
}

/// The Scintilla message a base-layer editor action sends in Notepad++, by what it does: Zed's
/// Home stops at the indent and at soft wraps, as `SCI_VCHOMEWRAP` does. Transpose, the kill ring
/// and the character palette have no Scintilla message and are not recorded.
pub(crate) fn scintilla_message(action: &dyn Action) -> Option<&'static str> {
    use editor::actions::{
        MoveToBeginningOfLine, MoveToEndOfLine, SelectToBeginningOfLine, SelectToEndOfLine,
    };
    let any = action.as_any();
    let home = |indent: bool, wraps: bool, extend: bool| match (indent, wraps, extend) {
        (true, true, false) => "SCI_VCHOMEWRAP",
        (true, true, true) => "SCI_VCHOMEWRAPEXTEND",
        (true, false, false) => "SCI_VCHOME",
        (true, false, true) => "SCI_VCHOMEEXTEND",
        (false, true, false) => "SCI_HOMEWRAP",
        (false, true, true) => "SCI_HOMEWRAPEXTEND",
        (false, false, false) => "SCI_HOME",
        (false, false, true) => "SCI_HOMEEXTEND",
    };
    if let Some(a) = any.downcast_ref::<MoveToBeginningOfLine>() {
        return Some(home(a.stop_at_indent, a.stop_at_soft_wraps, false));
    }
    // The Select variants keep `stop_at_soft_wraps` private: they are matched against built ones.
    let is = |built: anyhow::Result<Box<dyn Action>>| {
        built.is_ok_and(|built| action.partial_eq(built.as_ref()))
    };
    if any.is::<SelectToBeginningOfLine>() {
        for (indent, wraps) in [(true, true), (true, false), (false, true), (false, false)] {
            let fields =
                serde_json::json!({ "stop_at_indent": indent, "stop_at_soft_wraps": wraps });
            if is(SelectToBeginningOfLine::build(fields)) {
                return Some(home(indent, wraps, true));
            }
        }
    }
    let end = |wraps: bool, extend: bool| match (wraps, extend) {
        (true, false) => "SCI_LINEENDWRAP",
        (true, true) => "SCI_LINEENDWRAPEXTEND",
        (false, false) => "SCI_LINEEND",
        (false, true) => "SCI_LINEENDEXTEND",
    };
    if let Some(a) = any.downcast_ref::<MoveToEndOfLine>() {
        return Some(end(a.stop_at_soft_wraps, false));
    }
    if any.is::<SelectToEndOfLine>() {
        for wraps in [true, false] {
            let fields = serde_json::json!({ "stop_at_soft_wraps": wraps });
            if is(SelectToEndOfLine::build(fields)) {
                return Some(end(wraps, true));
            }
        }
    }
    Some(match action.name() {
        "editor::MoveLeft" => "SCI_CHARLEFT",
        "editor::MoveRight" => "SCI_CHARRIGHT",
        "editor::MoveUp" => "SCI_LINEUP",
        "editor::MoveDown" => "SCI_LINEDOWN",
        "editor::SelectLeft" => "SCI_CHARLEFTEXTEND",
        "editor::SelectRight" => "SCI_CHARRIGHTEXTEND",
        "editor::SelectUp" => "SCI_LINEUPEXTEND",
        "editor::SelectDown" => "SCI_LINEDOWNEXTEND",
        "editor::MovePageUp" => "SCI_PAGEUP",
        "editor::MovePageDown" => "SCI_PAGEDOWN",
        "editor::SelectPageUp" => "SCI_PAGEUPEXTEND",
        "editor::SelectPageDown" => "SCI_PAGEDOWNEXTEND",
        "editor::MoveToPreviousWordStart" => "SCI_WORDLEFT",
        "editor::MoveToNextWordEnd" => "SCI_WORDRIGHTEND",
        "editor::SelectToPreviousWordStart" => "SCI_WORDLEFTEXTEND",
        "editor::SelectToNextWordEnd" => "SCI_WORDRIGHTENDEXTEND",
        "editor::MoveToBeginning" => "SCI_DOCUMENTSTART",
        "editor::MoveToEnd" => "SCI_DOCUMENTEND",
        "editor::SelectToBeginning" => "SCI_DOCUMENTSTARTEXTEND",
        "editor::SelectToEnd" => "SCI_DOCUMENTENDEXTEND",
        "editor::Backspace" => "SCI_DELETEBACK",
        "editor::Delete" => "SCI_CLEAR",
        "editor::DeleteToBeginningOfLine" => "SCI_DELLINELEFT",
        "editor::DeleteToEndOfLine" => "SCI_DELLINERIGHT",
        "editor::DeleteToPreviousWordStart" => "SCI_DELWORDLEFT",
        "editor::DeleteToNextWordEnd" => "SCI_DELWORDRIGHTEND",
        "editor::Tab" => "SCI_TAB",
        "editor::Backtab" => "SCI_BACKTAB",
        "editor::Cancel" => "SCI_CANCEL",
        _ => return None,
    })
}

/// A keystroke whose action a pane editor performed, while recording. A key bound to `NppCommand`
/// is the funnel's to record. Enter records its line ending one character at a time, as
/// Scintilla reports it (`S/Editor.cxx:3354-3361`), so the EOL rule makes it one `SCI_NEWLINE`.
fn record_keystroke(action: &dyn Action, window: &mut Window, cx: &mut App) {
    flush_pending_inputs(window, cx);
    let Some(multi) = window.root::<MultiWorkspace>().flatten() else {
        return;
    };
    let workspace = multi.read(cx).workspace().clone();
    let Some(editor) = focused_pane_editor(workspace.read(cx), window, cx) else {
        return;
    };
    let eol = document_eol(&editor, cx);
    let windows = eol == "\r\n";
    let steps: Vec<Step> = if action.name() == "editor::Newline" {
        eol.chars()
            .map(|ch| Step::Text {
                message: SCI_REPLACESEL,
                wparam: 0,
                text: ch.to_string(),
            })
            .collect()
    } else {
        let Some(message) = scintilla_message(action)
            .map(|message| directional_message(message, &editor, cx))
            .and_then(npp_core::macros::value)
        else {
            return;
        };
        vec![Step::Message {
            message,
            wparam: 0,
            lparam: 0,
        }]
    };
    record(cx, |recorded| {
        for step in steps {
            record_message(recorded, step, windows);
        }
    });
}

/// The messages assigned to physical keys in an RTL view (ScintillaEditView.cpp:4571–4592).
/// Playback uses the already-resolved logical message.
pub(crate) fn directional_message(
    message: &'static str,
    editor: &Entity<Editor>,
    cx: &App,
) -> &'static str {
    if editor.read(cx).text_direction(cx) != Some(gpui::TextDirection::RightToLeft) {
        return message;
    }
    match message {
        "SCI_CHARLEFT" => "SCI_CHARRIGHT",
        "SCI_CHARRIGHT" => "SCI_CHARLEFT",
        "SCI_CHARLEFTEXTEND" => "SCI_CHARRIGHTEXTEND",
        "SCI_CHARRIGHTEXTEND" => "SCI_CHARLEFTEXTEND",
        "SCI_WORDLEFT" => "SCI_WORDRIGHT",
        "SCI_WORDRIGHTEND" => "SCI_WORDLEFT",
        "SCI_WORDLEFTEXTEND" => "SCI_WORDRIGHTEXTEND",
        "SCI_WORDRIGHTENDEXTEND" => "SCI_WORDLEFTEXTEND",
        _ => message,
    }
}

/// What the recorder keeps for one pane editor: its text and its carets before the edit an input
/// makes (each `BufferEdited` and `SelectionsChanged` follows the `InputHandled` that caused it),
/// and whether a composition is open.
struct Watch {
    before: text::BufferSnapshot,
    /// Each selection's caret, in UTF-16, the newest last.
    carets: Vec<isize>,
    composing: bool,
}

/// `editor`'s carets in UTF-16, the newest last.
fn caret_offsets(editor: &mut Editor, cx: &mut App) -> Vec<isize> {
    let snapshot = editor.display_snapshot(cx);
    let mut selections = editor
        .selections
        .all::<editor::MultiBufferOffsetUtf16>(&snapshot);
    selections.sort_by_key(|selection| selection.id);
    selections
        .iter()
        .map(|selection| selection.head().0.0 as isize)
        .collect()
}

fn buffer_text(editor: &Editor, cx: &App) -> Option<text::BufferSnapshot> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    Some(buffer.read(cx).text_snapshot())
}

/// Text a pane editor took, once its update is over: text still marked is being composed and is
/// not recorded; the committed text is (`S/Editor.cxx:2179-2182`). An input that replaces a range
/// (relative to the caret, in UTF-16) records the moves that select that range first, counted in
/// Scintilla's scalar steps. A commit's range is the composition, which was never recorded, so it records
/// the text alone.
fn record_input(
    editor: Entity<Editor>,
    text: String,
    range: Option<Range<isize>>,
    watch: Rc<RefCell<Watch>>,
    window: &mut Window,
    cx: &mut App,
) {
    let (before, carets) = {
        let watch = watch.borrow();
        (watch.before.clone(), watch.carets.clone())
    };
    if let RecorderPhase::Recording { pending_inputs } = &mut cx.default_global::<Recorder>().phase
    {
        pending_inputs.push(PendingInput {
            editor: editor.downgrade(),
            text,
            range,
            before,
            carets,
            watch,
        });
        window.defer(cx, flush_pending_inputs);
    }
}

/// Drains and records any queued `InputHandled` commits in FIFO order.
fn flush_pending_inputs(window: &mut Window, cx: &mut App) {
    if !recording(cx) {
        return;
    }
    let pending = match &mut cx.global_mut::<Recorder>().phase {
        RecorderPhase::Recording { pending_inputs } => std::mem::take(pending_inputs),
        _ => return,
    };
    for item in pending {
        let Some(editor) = item.editor.upgrade() else {
            continue;
        };
        let composing = editor.update(cx, |editor, cx| {
            editor.marked_text_range(window, cx).is_some()
        });
        if composing {
            item.watch.borrow_mut().composing = true;
            continue;
        }
        let commit = std::mem::take(&mut item.watch.borrow_mut().composing);
        let mut steps = Vec::new();
        if let Some(range) = item.range.filter(|range| !commit && !range.is_empty()) {
            // Zed replaced `range` relative to each caret as it was before the edit
            // (`editor/src/input.rs:43-66`); the moves select it from every caret at once, so
            // they are the same from each.
            let mut each = item
                .carets
                .iter()
                .map(|&caret| selecting_moves(item.before.as_rope(), caret, range.clone()));
            steps = each.next().unwrap_or_default();
            if each.any(|moves| moves != steps) {
                refuse(
                    cx,
                    "a replacement input selected text of different lengths at its carets, \
                     which Scintilla's moves cannot repeat",
                );
            }
        }
        let windows = document_eol(&editor, cx) == "\r\n";
        record(cx, |recorded| {
            for step in steps {
                record_message(recorded, step, windows);
            }
            let step = Step::Text {
                message: SCI_REPLACESEL,
                wparam: 0,
                text: item.text,
            };
            record_message(recorded, step, windows);
        });
    }
}

/// The steps that take an empty selection at UTF-16 offset `caret` of `text` to one over
/// `caret + range`, with the caret at its start, as Scintilla's CHARLEFT, CHARRIGHT and
/// CHARLEFTEXTEND do; each counts UTF-8 scalars (Editor.cxx:3645-3652,917-919).
fn selecting_moves(text: &rope::Rope, caret: isize, range: Range<isize>) -> Vec<Step> {
    let byte = |utf16: isize| text.offset_utf16_to_offset(rope::OffsetUtf16(utf16.max(0) as usize));
    let steps = |from: isize, to: isize| {
        let (from, to) = (byte(from.min(to)), byte(from.max(to)));
        text.chunks_in_range(from..to)
            .collect::<String>()
            .chars()
            .count()
    };
    let message = |name| Step::Message {
        message: npp_core::macros::value(name).expect("a Scintilla message"),
        wparam: 0,
        lparam: 0,
    };
    let end = caret + range.end;
    let mut moves = Vec::new();
    let to_end = if range.end < 0 {
        "SCI_CHARLEFT"
    } else {
        "SCI_CHARRIGHT"
    };
    moves.extend(std::iter::repeat_n(message(to_end), steps(caret, end)));
    let extend = message("SCI_CHARLEFTEXTEND");
    moves.extend(std::iter::repeat_n(extend, steps(caret + range.start, end)));
    moves
}

pub(crate) fn init(cx: &mut App) {
    cx.observe_keystrokes(|event, window, cx| {
        if let Some(action) = event.action.as_deref()
            && recording(cx)
        {
            record_keystroke(action, window, cx);
        }
    })
    .detach();
    // Each editor a pane holds is subscribed once. A tab moved to another pane is added again
    // (`workspace/src/workspace.rs:6288-6292`), and its subscription goes when no pane holds it.
    cx.observe_new(|_: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        let mut editors = HashMap::<EntityId, Subscription>::default();
        cx.subscribe_in(
            &cx.entity(),
            window,
            move |workspace, _, event: &workspace::Event, window, cx| match event {
                workspace::Event::ItemAdded { item } => {
                    let Some(editor) = item.act_as::<Editor>(cx) else {
                        return;
                    };
                    let Some(before) = buffer_text(editor.read(cx), cx) else {
                        return;
                    };
                    editors.entry(item.item_id()).or_insert_with(|| {
                        let carets = editor.update(cx, |editor, cx| caret_offsets(editor, cx));
                        let watch = Rc::new(RefCell::new(Watch {
                            before,
                            carets,
                            composing: false,
                        }));
                        cx.subscribe_in(
                            &editor,
                            window,
                            move |_, editor, event: &EditorEvent, window, cx| match event {
                                EditorEvent::InputHandled {
                                    text,
                                    utf16_range_to_replace,
                                } if recording(cx) => record_input(
                                    editor.clone(),
                                    text.to_string(),
                                    utf16_range_to_replace.clone(),
                                    watch.clone(),
                                    window,
                                    cx,
                                ),
                                EditorEvent::BufferEdited => {
                                    if let Some(now) = buffer_text(editor.read(cx), cx) {
                                        watch.borrow_mut().before = now;
                                    }
                                }
                                EditorEvent::SelectionsChanged { .. } => {
                                    let now =
                                        editor.update(cx, |editor, cx| caret_offsets(editor, cx));
                                    watch.borrow_mut().carets = now;
                                }
                                _ => {}
                            },
                        )
                    });
                }
                workspace::Event::ItemRemoved { item_id } => {
                    let held = workspace
                        .panes()
                        .iter()
                        .any(|pane| pane.read(cx).items().any(|item| item.item_id() == *item_id));
                    if !held {
                        editors.remove(item_id);
                    }
                }
                _ => {}
            },
        )
        .detach();
    })
    .detach();
}

/// Macro › Run a Macro Multiple Times... (`RunMacroDlg`, `WinControls/shortcut/RunMacroDlg.cpp`):
/// the macro to run, "Current recorded macro" first when one is recorded and not being recorded,
/// then the saved ones (`initMacroList`, 24-41); a count of at most four digits, below 1 read as
/// 1 (52-55, 168-182), or "Run until the end of file". Run plays it once `shortcuts.xml` is
/// trusted (`NppBigSwitch.cpp:1683-1730`) and closes the dialog, where Notepad++'s stays open.
pub(crate) struct RunMacroDialog {
    choices: Vec<String>,
    /// Whether the first choice is the current recording.
    current: bool,
    selected: usize,
    count: Entity<Editor>,
    until_eof: bool,
    error: Option<gpui::SharedString>,
    workspace: gpui::WeakEntity<Workspace>,
}

impl RunMacroDialog {
    fn new(
        workspace: gpui::WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let current = !recorded(cx).is_empty() && !recording(cx);
        let mut choices = Vec::new();
        if current {
            choices.push("Current recorded macro".to_string());
        }
        choices.extend(
            crate::user_shortcuts::shortcuts(cx)
                .macros
                .into_iter()
                .map(|m| m.name),
        );
        Self {
            choices,
            current,
            selected: 0,
            count: crate::dialog::field("1", window, cx),
            until_eof: false,
            error: None,
            workspace,
        }
    }

    fn times(&self, cx: &App) -> Result<Times, String> {
        if self.until_eof {
            return Ok(Times::UntilEof);
        }
        let text = crate::dialog::text(&self.count, cx);
        let text = text.trim();
        if text.is_empty() {
            return Ok(Times::Count(1));
        }
        match text.parse::<usize>() {
            Ok(count) if count <= 9999 => Ok(Times::Count(count.max(1))),
            _ => Err("Enter a number of times from 1 to 9999.".to_string()),
        }
    }

    pub(crate) fn confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Run does nothing with no macro to pick (RunMacroDlg.cpp:150-156).
        if self.choices.is_empty() {
            return;
        }
        let times = match self.times(cx) {
            Ok(times) => times,
            Err(message) => {
                self.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        let saved = if self.current {
            self.selected.checked_sub(1)
        } else {
            Some(self.selected)
        };
        cx.emit(gpui::DismissEvent);
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| match saved {
                None => {
                    if recording(cx) {
                        return;
                    }
                    let steps = recorded(cx);
                    let refused = cx.try_global::<Recorder>().and_then(|r| r.refused);
                    play_steps(steps, refused, times, workspace, window, cx).detach_and_log_err(cx);
                }
                Some(index) => {
                    crate::user_shortcuts::guarded(
                        window,
                        cx,
                        move |trusted, workspace, window, cx| {
                            if recording(cx) {
                                return super::done();
                            }
                            let Some(saved) = trusted.macros.get(index) else {
                                return super::done();
                            };
                            let steps = saved
                                .steps
                                .iter()
                                .map(npp_core::macros::from_file)
                                .collect();
                            play_steps(steps, None, times, workspace, window, cx)
                        },
                    )
                    .detach_and_log_err(cx);
                }
            });
        });
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(gpui::DismissEvent);
    }

    #[cfg(test)]
    pub(crate) fn set(
        &mut self,
        selected: usize,
        count: &str,
        until_eof: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = selected;
        self.until_eof = until_eof;
        self.count
            .update(cx, |field, cx| field.set_text(count, window, cx));
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for RunMacroDialog {}

impl workspace::ModalView for RunMacroDialog {}

impl gpui::Focusable for RunMacroDialog {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.count.focus_handle(cx)
    }
}

impl gpui::Render for RunMacroDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use ui::prelude::*;
        let choices = ui::v_flex()
            .gap_1()
            .children(self.choices.iter().enumerate().map(|(index, name)| {
                crate::dialog::choice(
                    gpui::SharedString::from(format!("multi-macro-{index}")),
                    name,
                    index == self.selected,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = index;
                    cx.notify();
                }))
            }));
        crate::dialog::frame("RunMacroDialog", "Run a Macro Multiple Times", cx)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .child(crate::dialog::row("Macro to run:", choices))
            .child(
                ui::h_flex()
                    .gap_2()
                    .child(
                        crate::dialog::choice("multi-times", "Run", !self.until_eof).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.until_eof = false;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .w(rems(4.))
                            .child(crate::dialog::boxed(&self.count, cx)),
                    )
                    .child(ui::Label::new("times")),
            )
            .child(
                crate::dialog::choice("multi-eof", "Run until the end of file", self.until_eof)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.until_eof = true;
                        cx.notify();
                    })),
            )
            .children(crate::dialog::error(self.error.as_ref()))
            .child(
                ui::h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        ui::Button::new("multi-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(gpui::DismissEvent))),
                    )
                    .child(
                        ui::Button::new("multi-run", "Run")
                            .disabled(self.choices.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm(&menu::Confirm, window, cx)
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{
        Entity, EntityInputHandler as _, Focusable as _, TestAppContext, VisualTestContext,
        WindowHandle,
    };
    use npp_core::macros::{SCI_REPLACESEL, Step, value};
    use npp_core::menu::CommandId;
    use workspace::{MultiWorkspace, NewFile, Workspace};

    use super::{recorded, recording};
    use crate::menus::NppCommand;

    fn command(name: &str) -> CommandId {
        npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .chain(
                npp_core::shortcuts::DEFAULT_SHORTCUTS
                    .iter()
                    .map(|row| row.command),
            )
            .find(|id| id.name == name)
            .expect("a Notepad++ command")
    }

    fn sci(name: &str) -> Step {
        Step::Message {
            message: value(name).expect("a Scintilla message"),
            wparam: 0,
            lparam: 0,
        }
    }

    fn typed(text: &str) -> Step {
        Step::Text {
            message: SCI_REPLACESEL,
            wparam: 0,
            text: text.into(),
        }
    }

    /// Tessera's key for a Notepad++ command, as the keymap binds it.
    fn key(name: &str) -> String {
        npp_core::keys::bindings(
            npp_core::keys::OptionLayout::TypesCharacters,
            &npp_core::formats::shortcuts::Shortcuts::default(),
            |_| true,
        )
        .bound
        .into_iter()
        .find(|(id, _)| id.name == name)
        .map(|(_, chord)| chord.keystroke())
        .expect("a default key")
    }

    /// A window set up as `main` sets Tessera up, with its keymap and one
    /// untitled editor holding `text` with the caret at the start.
    async fn window(
        text: &str,
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| {
            crate::keymap::load(cx);
            crate::preferences::replace_tabs_by_spaces(cx);
        });
        let project = project::Project::test(app_state.fs.clone(), [], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an untitled editor");
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_text(text, window, cx);
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges(
                            [editor::MultiBufferOffset(0)..editor::MultiBufferOffset(0)],
                        )
                    });
                });
                window.focus(&editor.focus_handle(cx), cx);
            })
            .expect("window");
        cx.run_until_parked();
        (window, workspace, editor)
    }

    fn perform(name: &str, cx: &mut VisualTestContext) {
        cx.dispatch_action(NppCommand { id: command(name) });
        cx.run_until_parked();
    }

    /// Typed text, Enter, a base-layer motion, Cut, Paste and Copy by their Notepad++ keys, and a
    /// recordable menu command record as Notepad++ records them: text as SCI_REPLACESEL, Enter as
    /// one SCI_NEWLINE, Cut, Copy and Paste as their Scintilla messages (NppCommands.cpp:495-660,
    /// 4615-4621) and the command as a type-2 step. The toggle key stops the recording.
    #[gpui::test]
    async fn recording_matches_fixture(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        assert!(cx.update(|_, cx| recording(cx)));
        cx.simulate_input("ab");
        cx.simulate_keystrokes("enter shift-right");
        cx.simulate_keystrokes(&key("IDM_EDIT_CUT"));
        cx.simulate_keystrokes(&key("IDM_EDIT_PASTE"));
        cx.simulate_keystrokes(&key("IDM_EDIT_COPY"));
        perform("IDM_EDIT_UPPERCASE", cx);
        cx.simulate_keystrokes(&key("IDC_EDIT_TOGGLEMACRORECORDING"));
        cx.run_until_parked();
        assert!(!cx.update(|_, cx| recording(cx)));
        assert_eq!(
            cx.update(|_, cx| recorded(cx)),
            [
                typed("a"),
                typed("b"),
                sci("SCI_NEWLINE"),
                sci("SCI_CHARRIGHTEXTEND"),
                sci("SCI_CUT"),
                sci("SCI_PASTE"),
                sci("SCI_COPYALLOWLINE"),
                Step::Command(command("IDM_EDIT_UPPERCASE").value),
            ]
        );
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)).lines().next(),
            Some("ab")
        );
        // Starting again clears the macro (NppCommands.cpp:1462).
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        assert!(cx.update(|_, cx| recorded(cx)).is_empty());
    }

    /// Text and keys in the Find window record nothing, Select All's key included; the
    /// document's do (MACRO-REC-1): Notepad++ records its commands from the editor only.
    #[gpui::test]
    async fn find_window_typing_and_keys_not_recorded(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        perform("IDM_SEARCH_FIND", cx);
        let find: gpui::AnyWindowHandle = crate::find_window::tests::find_window(cx).into();
        TestAppContext::simulate_input(cx, find, "on");
        TestAppContext::simulate_keystrokes(cx, find, "left backspace");
        TestAppContext::simulate_keystrokes(cx, find, &key("IDM_EDIT_SELECTALL"));
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| recorded(cx)), []);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "one");
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
        cx.simulate_input("x");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| recorded(cx)), [typed("x")]);
    }

    /// Text being composed (marked) is not recorded; the committed text is, as Scintilla drops
    /// tentative input (`S/Editor.cxx:2179-2182`).
    #[gpui::test]
    async fn marked_text_is_not_recorded(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "´", None, window, cx)
        });
        cx.run_until_parked();
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_text_in_range(None, "é", window, cx)
        });
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "é");
        assert_eq!(cx.update(|_, cx| recorded(cx)), [typed("é")]);
    }

    /// The editor's newest selection as (anchor, caret) byte offsets.
    fn selection(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (usize, usize) {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let s = editor
                .selections
                .newest::<editor::MultiBufferOffset>(&snapshot);
            let (start, end) = (s.start.0, s.end.0);
            if s.reversed {
                (end, start)
            } else {
                (start, end)
            }
        })
    }

    fn select(editor: &Entity<Editor>, anchor: usize, caret: usize, cx: &mut VisualTestContext) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    editor::MultiBufferOffset(anchor)..editor::MultiBufferOffset(caret)
                ])
            });
        });
    }

    /// Plays `steps` as the current macro through Macro > Playback.
    fn play(steps: Vec<Step>, cx: &mut VisualTestContext) {
        cx.update(|_, cx| super::set_macro(steps, cx));
        perform("IDM_MACRO_PLAYBACKRECORDEDMACRO", cx);
        settle(cx);
    }

    /// Waits for playback to end or stop at a prompt.
    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..50 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // A playback waiting on the disk (a save, a reload) ends later under load; one stopped
        // at a prompt waits for the test's answer.
        let started = std::time::Instant::now();
        while cx.update(|_, cx| super::playing(cx)) && !cx.has_pending_prompt() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "playback did not end"
            );
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The approx rows CHARLEFT, CHARRIGHT and their EXTENDs, against Scintilla's
    /// `Editor::SelectionMove` (`S/Editor.cxx:3708-3751`): with a selection, CharLeft goes to its
    /// start and CharRight to its end; an empty one moves one character; an EXTEND moves the caret
    /// and keeps the anchor. The difference: Zed moves over a grapheme cluster, Scintilla one byte
    /// and then out of a UTF-8 trail byte only (`S/Editor.cxx:3645-3652`, 917-919;
    /// `S/Document.cxx:833-862`), so after "e" + U+0301 Notepad++'s caret stops between the two
    /// (byte 1).
    #[gpui::test]
    async fn char_moves_match_scintilla(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("abc", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // (message, anchor, caret before) -> Notepad++'s (anchor, caret) after.
        for (message, before, notepad) in [
            ("SCI_CHARLEFT", (1, 2), (1, 1)),
            ("SCI_CHARRIGHT", (1, 2), (2, 2)),
            ("SCI_CHARLEFT", (2, 1), (1, 1)),
            ("SCI_CHARRIGHT", (1, 1), (2, 2)),
            ("SCI_CHARLEFT", (1, 1), (0, 0)),
            ("SCI_CHARRIGHTEXTEND", (1, 2), (1, 3)),
            ("SCI_CHARLEFTEXTEND", (1, 2), (1, 1)),
            ("SCI_CHARLEFTEXTEND", (2, 2), (2, 1)),
        ] {
            select(&editor, before.0, before.1, cx);
            play(vec![sci(message)], cx);
            assert_eq!(selection(&editor, cx), notepad, "{message} from {before:?}");
        }
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("e\u{301}x", window, cx)
        });
        select(&editor, 0, 0, cx);
        play(vec![sci("SCI_CHARRIGHT")], cx);
        let (notepad, tessera) = ((1, 1), selection(&editor, cx));
        assert_eq!(
            tessera, notepad,
            "Scintilla steps one scalar, before U+0301"
        );
    }

    /// SCI_REPLACESEL: Scintilla replaces the selection with the text, so "(" over "x" in "axc"
    /// gives "a(c". Tessera plays it as typed input, as Notepad++ follows a text step with
    /// SCN_CHARADDED so its own auto-completion reacts (`shortcut.cpp:1092-1106`). Zed's bracket
    /// wrapping is off (`use_auto_surround`, EDIT-PAIR-1), so a bracket gives the same.
    #[gpui::test]
    async fn typed_text_matches_replacesel(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("abc", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        select(&editor, 1, 2, cx);
        play(vec![typed("x")], cx);
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "axc",
            "plain text is exact"
        );
        select(&editor, 1, 2, cx);
        play(vec![typed("(")], cx);
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "a(c",
            "a bracket replaces the selection"
        );
    }

    /// A macro holding a step Tessera cannot play is refused whole, before any step runs
    /// (MACRO-STEP-1's deviation); a step `isMacroable` rejects is skipped, as Notepad++ skips it.
    #[gpui::test]
    async fn unmapped_step_refuses_macro(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for refused in [
            sci("SCI_EDITTOGGLEOVERTYPE"),
            sci("SCI_GOTOLINE"),
            Step::SavedSearch {
                message: 1700,
                wparam: 0,
                lparam: 0,
                text: String::new(),
            },
        ] {
            assert!(
                super::playable(&[typed("x"), refused.clone()]).is_err(),
                "{refused:?}"
            );
            play(vec![typed("x"), refused], cx);
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "one");
            cx.simulate_prompt_answer("OK");
        }
        play(vec![typed("x"), sci("SCI_LINEINDENT"), typed("y")], cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "xyone");
    }

    /// A recording, played back on the text it was recorded from, gives the same text.
    #[gpui::test]
    async fn playback_replays_the_recording(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.simulate_input("ab");
        cx.simulate_keystrokes("enter shift-right");
        cx.simulate_keystrokes(&key("IDM_EDIT_CUT"));
        cx.simulate_keystrokes("right backspace");
        cx.simulate_input("z");
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        let recorded_text = editor.read_with(cx, |e, cx| e.text(cx));
        assert_eq!(recorded_text, "ab\nze");
        editor.update_in(cx, |editor, window, cx| editor.set_text("one", window, cx));
        select(&editor, 0, 0, cx);
        play(cx.update(|_, cx| recorded(cx)), cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), recorded_text);
    }

    /// The word keys, which Tessera performs (EDIT-WORD-1, `words::word_key`), still record as
    /// their Scintilla messages, and the recording replays them.
    #[gpui::test]
    async fn word_keys_record_and_replay(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one two three four", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        select(&editor, 18, 18, cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.simulate_keystrokes("alt-left alt-left alt-backspace");
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        assert_eq!(
            cx.update(|_, cx| recorded(cx)),
            [
                sci("SCI_WORDLEFT"),
                sci("SCI_WORDLEFT"),
                sci("SCI_DELWORDLEFT")
            ]
        );
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "one three four");
        select(&editor, 14, 14, cx);
        play(cx.update(|_, cx| recorded(cx)), cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "three four");
    }

    /// One Undo reverts a whole multi-step macro (`NppCommands.cpp:83-153`): typed text, Enter,
    /// motions, a deletion and a menu command.
    #[gpui::test]
    async fn playback_is_one_undo_per_document(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.simulate_input("ab");
        cx.simulate_keystrokes("enter backspace enter");
        cx.simulate_input("cd");
        cx.simulate_keystrokes("shift-left");
        perform("IDM_EDIT_UPPERCASE", cx);
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        let macro_ = cx.update(|_, cx| recorded(cx));
        assert!(macro_.len() >= 7, "{macro_:?}");
        let after_recording = editor.read_with(cx, |e, cx| e.text(cx));
        editor.update_in(cx, |editor, window, cx| editor.set_text("two", window, cx));
        select(&editor, 0, 0, cx);
        // Typing just before playback stays its own undo step.
        cx.simulate_input("q");
        play(macro_, cx);
        // The macro plays at the caret, after the "q".
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            format!("q{}two", after_recording.trim_end_matches("one"))
        );
        cx.dispatch_action(editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "qtwo");
    }

    /// Playback does nothing while recording (`NppCommands.cpp:1476-1481`), and is greyed then.
    #[gpui::test]
    async fn playback_does_nothing_while_recording(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.update(|_, cx| super::set_macro(vec![typed("x")], cx));
        perform("IDM_MACRO_PLAYBACKRECORDEDMACRO", cx);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "one");
    }

    /// A type-2 command takes effect before the next step, as Notepad++'s SendMessage does
    /// (`shortcut.cpp:1062-1065`): Select All then "x" leaves "x".
    #[gpui::test]
    async fn a_command_step_runs_before_the_next(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        play(
            vec![
                Step::Command(command("IDM_EDIT_SELECTALL").value),
                typed("x"),
            ],
            cx,
        );
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "x");
    }

    /// The exact rows against Scintilla: HOME and LINEEND go to the line's start and end, the
    /// DOCUMENT moves to the text's, LINEDELETE removes the line with its EOL, CLEAR the
    /// character after the caret, and COPY then PASTE inserts the copied text.
    #[gpui::test]
    async fn exact_rows_match_scintilla(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("ab\ncd", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (message, before, notepad) in [
            ("SCI_HOME", (4, 4), (3, 3)),
            ("SCI_LINEEND", (3, 3), (5, 5)),
            ("SCI_DOCUMENTSTART", (4, 4), (0, 0)),
            ("SCI_DOCUMENTEND", (1, 1), (5, 5)),
        ] {
            select(&editor, before.0, before.1, cx);
            play(vec![sci(message)], cx);
            assert_eq!(selection(&editor, cx), notepad, "{message} from {before:?}");
        }
        let text = |cx: &mut VisualTestContext| editor.read_with(cx, |e, cx| e.text(cx));
        let reset = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.set_text("ab\ncd", window, cx)
            })
        };
        select(&editor, 1, 1, cx);
        play(vec![sci("SCI_LINEDELETE")], cx);
        assert_eq!(text(cx), "cd");
        reset(cx);
        select(&editor, 0, 0, cx);
        play(vec![sci("SCI_CLEAR")], cx);
        assert_eq!(text(cx), "b\ncd");
        reset(cx);
        select(&editor, 0, 2, cx);
        play(
            vec![sci("SCI_COPY"), sci("SCI_DOCUMENTEND"), sci("SCI_PASTE")],
            cx,
        );
        assert_eq!(text(cx), "ab\ncdab");
        // DelLineLeft and DelLineRight delete from the line's start to the caret and from the
        // caret to its end (`S/Editor.cxx:3897-3904`); MoveSelectedLines moves the caret's line
        // (`S/Editor.cxx:1044`).
        reset(cx);
        select(&editor, 4, 4, cx);
        play(vec![sci("SCI_DELLINELEFT")], cx);
        assert_eq!(text(cx), "ab\nd");
        reset(cx);
        select(&editor, 1, 1, cx);
        play(vec![sci("SCI_DELLINERIGHT")], cx);
        assert_eq!(text(cx), "a\ncd");
        reset(cx);
        select(&editor, 1, 1, cx);
        play(vec![sci("SCI_MOVESELECTEDLINESDOWN")], cx);
        assert_eq!(text(cx), "cd\nab");
        play(vec![sci("SCI_MOVESELECTEDLINESUP")], cx);
        assert_eq!(text(cx), "ab\ncd");
        // The approx row SCI_SELECTALL: Scintilla selects everything with the caret at 0 and the
        // anchor at the end (`S/Editor.cxx:2449-2451`, 679). The difference: Zed leaves the caret
        // at the end, so a following move or extend starts from the other end.
        play(vec![sci("SCI_SELECTALL")], cx);
        let (notepad, tessera) = ((5, 0), selection(&editor, cx));
        assert_eq!(tessera, notepad, "Scintilla puts the caret at zero");
    }

    /// The messages a Tessera recording can hold that playback refuses: the observer's base-layer
    /// keys left unmapped until each has its fixture (MACRO-STEP-1). A recording holding one is
    /// refused whole.
    #[gpui::test]
    async fn unplayable_recorded_messages_are_listed(cx: &mut TestAppContext) {
        let _ = window("", cx).await;
        let names = cx.update(|cx| {
            let bindings = cx.key_bindings();
            let bindings = bindings.borrow();
            let mut names: Vec<&'static str> = bindings
                .bindings()
                .filter_map(|binding| super::scintilla_message(binding.action()))
                .collect();
            names.extend(["SCI_NEWLINE", "SCI_CUT", "SCI_COPY", "SCI_COPYALLOWLINE"]);
            names.extend(["SCI_LINEDELETE", "SCI_PASTE"]);
            names.extend(["SCI_MOVESELECTEDLINESUP", "SCI_MOVESELECTEDLINESDOWN"]);
            names.sort_unstable();
            names.dedup();
            names
        });
        let refused: Vec<_> = names
            .into_iter()
            .filter(|name| super::playable(&[sci(name)]).is_err())
            .collect();
        assert_eq!(refused, Vec::<&str>::new());
    }

    /// One macro on one text: Notepad++'s expected result, derived from the cited Scintilla
    /// lines, beside Tessera's, with the difference named when they differ.
    struct Fixture {
        steps: &'static [&'static str],
        text: &'static str,
        before: (usize, usize),
        /// (anchor, caret) and text after, in Notepad++.
        notepad: ((usize, usize), &'static str),
        /// The same in Tessera.
        tessera: ((usize, usize), &'static str),
        difference: &'static str,
    }

    async fn check(fixtures: &[Fixture], cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let mut wrong = Vec::new();
        for f in fixtures {
            let steps: Vec<Step> = f.steps.iter().map(|name| sci(name)).collect();
            let what = format!("{:?} from {:?} in {:?}", f.steps, f.before, f.text);
            editor.update_in(cx, |editor, window, cx| editor.set_text(f.text, window, cx));
            select(&editor, f.before.0, f.before.1, cx);
            if let Err(reason) = super::playable(&steps) {
                // A refused row passes only when its oracle expects nothing to change: a
                // refusal never stands in for a move the fixture expects.
                assert!(reason.contains("geometry"), "{what}: {reason}");
                assert_eq!(
                    f.tessera,
                    (f.before, f.text),
                    "{what}: refused ({reason}), but Tessera is expected to act"
                );
                play(steps, cx);
                assert_eq!(selection(&editor, cx), f.before);
                assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), f.text);
                continue;
            }
            play(steps, cx);
            let got = (
                selection(&editor, cx),
                editor.read_with(cx, |e, cx| e.text(cx)),
            );
            if (got.0, got.1.as_str()) != f.tessera {
                wrong.push(format!("{what}: Tessera gives {got:?}"));
            }
            assert_eq!(
                f.tessera == f.notepad,
                f.difference.is_empty(),
                "{what}: a difference is named exactly when the results differ"
            );
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    const LINES: &str = "abcd\nx\nabcd";

    /// LINEUP/DOWN and their EXTENDs move from the caret, not the selection's edge, keep the goal
    /// x (`S/Editor.cxx:3420-3466`, 3372-3417), and clamp below the last line to the document's
    /// end (`S/EditView.cxx:729-737`). Above the first line the clamped position is still on that
    /// line, so `PositionUpOrDown` seeks back to 0 (`S/Editor.cxx:3398-3405`). PAGEUP/DOWN move by a
    /// page from the caret with the same clamp (`S/Editor.cxx:3142-3182`); these documents are
    /// shorter than a page.
    #[gpui::test]
    async fn view_motion_fixtures_match_scintilla(cx: &mut TestAppContext) {
        let same = |steps, before, after| Fixture {
            steps,
            text: LINES,
            before,
            notepad: (after, LINES),
            tessera: (after, LINES),
            difference: "",
        };
        check(
            &[
                same(&["SCI_LINEDOWN"], (3, 3), (6, 6)),
                same(&["SCI_LINEDOWN", "SCI_LINEDOWN"], (3, 3), (10, 10)),
                same(&["SCI_LINEDOWN"], (9, 9), (11, 11)),
                same(&["SCI_LINEUP"], (2, 2), (0, 0)),
                same(&["SCI_LINEUP"], (10, 10), (6, 6)),
                same(&["SCI_LINEDOWN"], (1, 3), (6, 6)),
                same(&["SCI_LINEUP"], (10, 8), (6, 6)),
                same(&["SCI_LINEUP"], (7, 9), (6, 6)),
                same(&["SCI_LINEDOWNEXTEND"], (1, 1), (1, 6)),
                same(&["SCI_LINEUPEXTEND"], (10, 10), (10, 6)),
                same(&["SCI_LINEUPEXTEND"], (3, 3), (3, 0)),
                same(&["SCI_PAGEDOWN"], (1, 1), (11, 11)),
                same(&["SCI_PAGEUP"], (9, 9), (2, 2)),
                same(&["SCI_PAGEDOWNEXTEND"], (1, 1), (1, 11)),
                same(&["SCI_PAGEUPEXTEND"], (9, 9), (9, 2)),
            ],
            cx,
        )
        .await;
    }

    const INDENTED: &str = "  ab\ncd";
    const BLANK: &str = "   \nx";

    /// VCHOME goes to the line's first non-blank, or to its start when the caret is already there
    /// (`S/Document.cxx:581-591`), from the caret, collapsing a selection
    /// (`S/Editor.cxx:3680-3683`, 3733-3742). Without soft wrap, VCHOMEWRAP and LINEENDWRAP are
    /// VCHOME and LINEEND (`S/Editor.cxx:3616-3632`); the documents here do not wrap.
    #[gpui::test]
    async fn line_edges_match_scintilla(cx: &mut TestAppContext) {
        let same = |steps, text, before, after| Fixture {
            steps,
            text,
            before,
            notepad: (after, text),
            tessera: (after, text),
            difference: "",
        };
        check(
            &[
                same(&["SCI_VCHOME"], INDENTED, (3, 3), (2, 2)),
                same(&["SCI_VCHOME"], INDENTED, (2, 2), (0, 0)),
                same(&["SCI_VCHOME"], INDENTED, (0, 0), (2, 2)),
                same(&["SCI_VCHOME"], INDENTED, (1, 3), (2, 2)),
                same(&["SCI_VCHOME"], BLANK, (3, 3), (0, 0)),
                same(&["SCI_VCHOME"], BLANK, (0, 0), (3, 3)),
                same(&["SCI_VCHOMEEXTEND"], INDENTED, (4, 4), (4, 2)),
                same(&["SCI_VCHOMEWRAP"], INDENTED, (3, 3), (2, 2)),
                same(&["SCI_VCHOMEWRAP"], INDENTED, (2, 2), (0, 0)),
                same(&["SCI_VCHOMEWRAPEXTEND"], INDENTED, (4, 4), (4, 2)),
                same(&["SCI_VCHOMEWRAPEXTEND"], INDENTED, (4, 2), (4, 0)),
                same(&["SCI_LINEENDWRAP"], INDENTED, (1, 1), (4, 4)),
                same(&["SCI_LINEENDWRAP"], INDENTED, (2, 0), (4, 4)),
                same(&["SCI_LINEENDWRAPEXTEND"], INDENTED, (1, 1), (1, 4)),
            ],
            cx,
        )
        .await;
    }

    /// A recorded Undo plays without panicking. Notepad++ records it as IDM_EDIT_UNDO
    /// (`NppCommands.cpp:4432`) and plays it inside the macro's undo group, where Scintilla's Undo
    /// reverts what the group holds so far (`S/Document.cxx:1605-1616`,
    /// `S/UndoHistory.cxx:565-579`): the macro's own edits. One Undo afterwards reverts the edits
    /// after it.
    #[gpui::test]
    async fn recorded_undo_replays(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let text = |cx: &mut VisualTestContext| editor.read_with(cx, |e, cx| e.text(cx));
        cx.simulate_keystrokes("cmd-right");
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.simulate_input("ab");
        cx.simulate_keystrokes(&key("IDM_EDIT_UNDO"));
        cx.simulate_input("c");
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        // Test buffers group no typing (`text/src/text.rs:225-230`), so the recording's own Undo
        // removed only "b"; playback follows Notepad++'s group instead.
        assert_eq!(text(cx), "oneac");
        let macro_ = cx.update(|_, cx| recorded(cx));
        assert!(macro_.contains(&Step::Command(command("IDM_EDIT_UNDO").value)));
        editor.update_in(cx, |editor, window, cx| editor.set_text("one", window, cx));
        select(&editor, 3, 3, cx);
        // Typing before the macro stays its own undo step.
        cx.simulate_input("q");
        play(macro_, cx);
        assert_eq!(text(cx), "oneqc");
        cx.dispatch_action(editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(text(cx), "oneq");
    }

    fn active_text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an active editor");
        editor.read_with(cx, |e, cx| e.text(cx))
    }

    /// File > New in a macro adds its editor asynchronously (`editor/src/editor.rs:3017-3035`);
    /// playback waits for it, so the text after it goes to the new document, as in Notepad++.
    #[gpui::test]
    async fn new_then_text_goes_to_the_new_document(cx: &mut TestAppContext) {
        let (window, workspace, first) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        play(
            vec![Step::Command(command("IDM_FILE_NEW").value), typed("x")],
            cx,
        );
        assert_eq!(first.read_with(cx, |e, cx| e.text(cx)), "one");
        assert_eq!(active_text(&workspace, cx), "x");
    }

    /// File > Open is not recordable (it is not in `NppCommands.cpp:4418-4644`), and the Close All
    /// commands close documents asynchronously without a task playback can await: a macro
    /// holding one is refused, since the steps after it would edit another document.
    #[test]
    fn open_and_close_all_refuse_the_macro() {
        for name in [
            "IDM_FILE_OPEN",
            "IDM_FILE_CLOSEALL",
            "IDM_FILE_CLOSEALL_BUT_CURRENT",
        ] {
            let refused = super::playable(&[Step::Command(command(name).value), typed("x")]);
            assert!(refused.is_err(), "{name}");
        }
    }

    /// A tab moved to another pane is added again (`workspace/src/workspace.rs:6288-6292`); its
    /// typing is still recorded once.
    #[gpui::test]
    async fn a_moved_tab_records_each_character_once(cx: &mut TestAppContext) {
        let (window, workspace, _first) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_FILE_NEW", cx);
        cx.run_until_parked();
        let second = workspace
            .read_with(cx, |w, cx| w.active_item_as::<Editor>(cx))
            .expect("the new editor");
        // Move to Other View, through `workspace::move_active_item` (`workspace.rs:12565`).
        perform("IDM_VIEW_GOTO_ANOTHER_VIEW", cx);
        cx.run_until_parked();
        assert_eq!(workspace.read_with(cx, |w, _| w.panes().len()), 2);
        let focused = cx.update(|window, cx| second.focus_handle(cx).is_focused(window));
        assert!(focused);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.simulate_input("a");
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        assert_eq!(second.read_with(cx, |e, cx| e.text(cx)), "a");
        assert_eq!(cx.update(|_, cx| recorded(cx)), [typed("a")]);
    }

    /// An input that replaces text near the caret (press and hold, an accessibility completion)
    /// carries its range relative to the caret (`editor/src/input.rs:2885-2920`). It is recorded
    /// with macroable steps: CHARLEFT or CHARRIGHT to the range's end, CHARLEFTEXTEND over it,
    /// then REPLACESEL. The counts are Scintilla's scalar steps, so Tessera replays its
    /// own recording onto the same text.
    #[gpui::test]
    async fn replacement_input_replays_the_same_text(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let left = || sci("SCI_CHARLEFT");
        let extend = || sci("SCI_CHARLEFTEXTEND");
        // (text before, input, its range, text after, recorded steps)
        type Row = (
            &'static str,
            &'static str,
            std::ops::Range<isize>,
            &'static str,
            Vec<Step>,
        );
        let rows: Vec<Row> = vec![
            ("abe", "é", -1..0, "abé", vec![extend(), typed("é")]),
            // e and U+0301 are two Scintilla characters, so two Extend steps select both.
            (
                "abe\u{301}",
                "é",
                -2..0,
                "abé",
                vec![extend(), extend(), typed("é")],
            ),
            ("ab", "x", -2..-1, "xb", vec![left(), extend(), typed("x")]),
            ("ab", "x", 0..0, "abx", vec![typed("x")]),
        ];
        let mut wrong = Vec::new();
        for (before, input, range, after, steps) in rows {
            let reset = |cx: &mut VisualTestContext| {
                editor.update_in(cx, |editor, window, cx| editor.set_text(before, window, cx));
                select(&editor, before.len(), before.len(), cx);
            };
            reset(cx);
            perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
            editor.update_in(cx, |editor, window, cx| {
                editor.replay_insert_event(input, Some(range.clone()), window, cx)
            });
            cx.run_until_parked();
            perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
            let recorded = cx.update(|_, cx| recorded(cx));
            let typed_text = editor.read_with(cx, |e, cx| e.text(cx));
            reset(cx);
            play(recorded.clone(), cx);
            let played = editor.read_with(cx, |e, cx| e.text(cx));
            if typed_text != after || played != after || recorded != steps {
                wrong.push(format!(
                    "{before:?} {range:?}: typed {typed_text:?}, played {played:?}, \
                     recorded {recorded:?}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Next Tab activates its document synchronously (`workspace/src/pane.rs`, `activate_item`),
    /// so the text after it goes to that document.
    #[gpui::test]
    async fn next_tab_then_text_goes_to_the_next_document(cx: &mut TestAppContext) {
        let (window, workspace, first) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_FILE_NEW", cx);
        cx.run_until_parked();
        let second = workspace
            .read_with(cx, |w, cx| w.active_item_as::<Editor>(cx))
            .expect("the new editor");
        play(
            vec![
                Step::Command(command("IDM_VIEW_TAB_NEXT").value),
                typed("x"),
            ],
            cx,
        );
        assert_eq!(first.read_with(cx, |e, cx| e.text(cx)), "xone");
        assert_eq!(second.read_with(cx, |e, cx| e.text(cx)), "");
    }

    const WORDS: &str = "foo bar.baz  q";
    const LINE_BREAK: &str = "ab\ncd";

    /// WORDLEFT is `NextWordStart(caret, -1)`: back over spaces, then over one character class;
    /// WORDRIGHTEND is `NextWordEnd(caret, 1)`: forward over spaces, then over one class
    /// (`S/Document.cxx:2150-2231`). The classes are word (letters, digits, `_`), punctuation,
    /// space, and line end, a class of its own (`S/CharClassify.cxx`). Both move from the caret
    /// (`S/Editor.cxx:3653-3664`) and drop the selection unless extending.
    #[gpui::test]
    async fn word_moves_match_scintilla(cx: &mut TestAppContext) {
        let row = |steps, text, before, after| Fixture {
            steps,
            text,
            before,
            notepad: (after, text),
            tessera: (after, text),
            difference: "",
        };
        check(
            &[
                row(&["SCI_WORDLEFT"], WORDS, (14, 14), (13, 13)),
                row(&["SCI_WORDLEFT"], WORDS, (13, 13), (8, 8)),
                row(&["SCI_WORDLEFT"], WORDS, (8, 8), (7, 7)),
                row(&["SCI_WORDLEFT"], WORDS, (7, 7), (4, 4)),
                row(&["SCI_WORDLEFT"], WORDS, (4, 4), (0, 0)),
                row(&["SCI_WORDLEFT"], WORDS, (2, 2), (0, 0)),
                row(&["SCI_WORDLEFT"], WORDS, (1, 6), (4, 4)),
                Fixture {
                    steps: &["SCI_WORDLEFT"],
                    text: LINE_BREAK,
                    before: (3, 3),
                    notepad: ((2, 2), LINE_BREAK),
                    tessera: ((2, 2), LINE_BREAK),
                    difference: "",
                },
                row(&["SCI_WORDLEFT"], LINE_BREAK, (2, 2), (0, 0)),
                row(&["SCI_WORDLEFTEXTEND"], WORDS, (6, 6), (6, 4)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (0, 0), (3, 3)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (1, 1), (3, 3)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (3, 3), (7, 7)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (7, 7), (8, 8)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (8, 8), (11, 11)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (11, 11), (14, 14)),
                row(&["SCI_WORDRIGHTEND"], WORDS, (6, 1), (3, 3)),
                row(&["SCI_WORDRIGHTEND"], LINE_BREAK, (1, 1), (2, 2)),
                Fixture {
                    steps: &["SCI_WORDRIGHTEND"],
                    text: LINE_BREAK,
                    before: (2, 2),
                    notepad: ((3, 3), LINE_BREAK),
                    tessera: ((3, 3), LINE_BREAK),
                    difference: "",
                },
                row(&["SCI_WORDRIGHTENDEXTEND"], WORDS, (4, 4), (4, 7)),
            ],
            cx,
        )
        .await;
    }

    // Editor.cxx:3871 preserves anchor 3 while deleting [0,1), moving it to 2;
    // ClearSelection (:2268) subsequently deletes [0,2), leaving d. One Undo restores abcd.
    #[gpui::test]
    async fn model_line_delete_then_clear_is_one_undo(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("abcd", cx).await;
        let cx = &mut VisualTestContext::from_window(*window, cx);
        select(&editor, 3, 1, cx);
        play(vec![sci("SCI_DELLINELEFT"), sci("SCI_CLEAR")], cx);
        assert_eq!(editor.read_with(cx, |editor, cx| editor.text(cx)), "d");
        play(vec![Step::Command(command("IDM_EDIT_UNDO").value)], cx);
        assert_eq!(editor.read_with(cx, |editor, cx| editor.text(cx)), "abcd");
    }

    // Editor.cxx:3870-3906 applies line deletes to each caret; :3226 uses only the main
    // line. :2268 deletes b/e for Clear and both Backspaces, with no bracket/indent action.
    #[gpui::test]
    async fn model_deletes_keep_multiple_and_rectangular_selections(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for rectangle in [false, true] {
            for (name, text, ranges) in [
                ("SCI_DELLINELEFT", "bc\nef", vec![(1, 0), (4, 3)]),
                ("SCI_DELLINERIGHT", "a\nd", vec![(1, 1), (3, 3)]),
                ("SCI_LINEDELETE", "abc\n", vec![(2, 1), (4, 4)]),
                ("SCI_CLEAR", "ac\ndf", vec![(1, 1), (4, 4)]),
                ("SCI_DELETEBACK", "ac\ndf", vec![(1, 1), (4, 4)]),
                ("SCI_DELETEBACKNOTLINE", "ac\ndf", vec![(1, 1), (4, 4)]),
            ] {
                model_select(&editor, "abc\ndef", &[(2, 1), (6, 5)], rectangle, cx);
                play(vec![sci(name)], cx);
                assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), text, "{name}");
                assert_eq!(model_selections(&editor, cx), (ranges, rectangle), "{name}");
            }
        }
    }

    fn model_select(
        editor: &Entity<Editor>,
        text: &str,
        ranges: &[(usize, usize)],
        rectangle: bool,
        cx: &mut VisualTestContext,
    ) {
        use editor::MultiBufferOffset;
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text(text, window, cx);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges(
                    ranges
                        .iter()
                        .map(|&(a, c)| MultiBufferOffset(a)..MultiBufferOffset(c)),
                );
                if rectangle {
                    s.move_with(&mut |_, s| {
                        s.goal = language::SelectionGoal::HorizontalRange {
                            start: 0.0,
                            end: 0.0,
                        }
                    });
                }
            });
        });
    }

    fn model_selections(
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (Vec<(usize, usize)>, bool) {
        use editor::MultiBufferOffset;
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let mut all = editor.selections.all::<MultiBufferOffset>(&snapshot);
            all.sort_by_key(|s| s.id);
            let rectangle = all
                .iter()
                .all(|s| matches!(s.goal, language::SelectionGoal::HorizontalRange { .. }));
            (
                all.into_iter()
                    .map(|s| {
                        if s.reversed {
                            (s.end.0, s.start.0)
                        } else {
                            (s.start.0, s.end.0)
                        }
                    })
                    .collect(),
                rectangle,
            )
        })
    }

    // Editor::Indent (:4210-4248): Tab deletes bc then inserts to stop 4, while Backtab
    // outside the indentation only moves to stop 4. Inside blanks Tab changes indentation.
    #[gpui::test]
    async fn model_tabs_replace_single_line_selection(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (name, text, before, expected, caret) in [
            ("SCI_TAB", "abcd", (1, 3), "a   d", 4),
            ("SCI_TAB", "  ab", (1, 1), "    ab", 4),
            ("SCI_BACKTAB", "    ab", (6, 6), "    ab", 4),
        ] {
            assert!(super::playable(&[sci(name)]).is_ok(), "{name} refused");
            model_select(&editor, text, &[before], false, cx);
            play(vec![sci(name)], cx);
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), expected);
            assert_eq!(selection(&editor, cx), (caret, caret));
        }
    }

    // Editor.cxx:4064 drops additional STREAM selections only. Thus Clear removes d
    // with two ordinary ranges, but b and d with the rectangle; the main range is intact.
    #[gpui::test]
    async fn model_cancel_then_clear_preserves_rectangle(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (rectangle, ranges, text) in [
            (false, vec![(4, 5)], "ab\nc"),
            (true, vec![(1, 2), (4, 5)], "a\nc"),
        ] {
            model_select(&editor, "ab\ncd", &[(1, 2), (4, 5)], rectangle, cx);
            play(vec![sci("SCI_CANCEL")], cx);
            assert_eq!(model_selections(&editor, cx), (ranges, rectangle));
            play(vec![sci("SCI_CLEAR")], cx);
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), text);
        }
    }

    // SelectionMove (:3708-3751) steps one UTF-8 scalar, not a grapheme. After moving
    // right from 0, Clear deletes just U+0301, leaving ex. WordRightEnd from the LF
    // boundary at 2 stops at 3 (Document.cxx:2201-2233), so Clear deletes c, leaving ab\nd.
    #[gpui::test]
    async fn model_moves_then_clear_use_scintilla_boundaries(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (name, text, caret, expected) in [
            ("SCI_CHARRIGHT", "e\u{301}x", 0, "ex"),
            ("SCI_WORDRIGHTEND", "ab\ncd", 2, "ab\nd"),
        ] {
            model_select(&editor, text, &[(caret, caret)], false, cx);
            play(vec![sci(name), sci("SCI_CLEAR")], cx);
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), expected, "{name}");
        }
    }

    // Stuttered pages need the scroll position (:3142-3162), paragraphs skip folded lines
    // (:3468-3482), display-line moves need wrapped sublines, and RECTEXTEND needs rectangle
    // virtual space (Notepad_plus.cpp:422). Reject the WHOLE macro before the Clear edits.
    #[gpui::test]
    async fn geometry_moves_refuse_before_any_edit(cx: &mut TestAppContext) {
        let _ = window("abcd", cx).await;
        for name in [
            "SCI_STUTTEREDPAGEDOWN",
            "SCI_PARAUP",
            "SCI_LINEUPRECTEXTEND",
            "SCI_PAGEDOWNRECTEXTEND",
            "SCI_HOMEDISPLAY",
            "SCI_LINEENDDISPLAYEXTEND",
        ] {
            let reason = super::playable(&[sci("SCI_CLEAR"), sci(name)])
                .err()
                .expect("geometry move must be refused");
            assert!(reason.contains("geometry"), "{name}: {reason}");
        }
    }

    /// Down, Down, End and "x", recorded by their keys on "abcd\nx\nabcd" from column 3, and
    /// replayed from column 4 of "hello\nab\nhello world". Notepad++: Down stops at the end of
    /// "ab" (8), Down returns to column 4 (13), End goes to the line's end (20) and "x" lands
    /// there (`S/Editor.cxx:3420-3466`, :3625-3632). End records SCI_LINEENDWRAP, LINEEND here.
    #[gpui::test]
    async fn down_down_end_replays_as_notepad(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("abcd\nx\nabcd", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        select(&editor, 3, 3, cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.simulate_keystrokes("down down end");
        cx.simulate_input("x");
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "abcd\nx\nabcdx");
        let recorded = cx.update(|_, cx| recorded(cx));
        assert_eq!(
            recorded,
            [
                sci("SCI_LINEDOWN"),
                sci("SCI_LINEDOWN"),
                sci("SCI_LINEENDWRAP"),
                typed("x")
            ]
        );
        editor.update_in(cx, |e, window, cx| {
            e.set_text("hello\nab\nhello world", window, cx)
        });
        select(&editor, 4, 4, cx);
        play(recorded, cx);
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "hello\nab\nhello worldx"
        );
    }

    /// Scintilla keeps lastXChosen across consecutive vertical moves and resets it on any other
    /// move (SetLastXChosen after HorizontalMove, `S/Editor.cxx:3850`), even one that leaves the
    /// caret where it was. From column 4 of "hello\nab\nhello": Down, Down reaches column 4
    /// (13), so "x" gives "hellxo"; with LINEEND at the end of "ab" between them the goal is
    /// column 2 (11), giving "hexllo".
    #[gpui::test]
    async fn the_column_is_remembered_until_another_move(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (steps, expected) in [
            (
                vec![sci("SCI_LINEDOWN"), sci("SCI_LINEDOWN"), typed("x")],
                "hello\nab\nhellxo",
            ),
            (
                vec![
                    sci("SCI_LINEDOWN"),
                    sci("SCI_LINEEND"),
                    sci("SCI_LINEDOWN"),
                    typed("x"),
                ],
                "hello\nab\nhexllo",
            ),
            (
                vec![
                    sci("SCI_LINEDOWN"),
                    sci("SCI_CANCEL"),
                    sci("SCI_LINEDOWN"),
                    typed("x"),
                ],
                "hello\nab\nhellxo",
            ),
            // Copy keeps it (:6321-6323): the second extend reaches column 4 (4,13), and "x"
            // replaces "lo\nab\nhell".
            (
                vec![
                    sci("SCI_LINEDOWNEXTEND"),
                    sci("SCI_COPY"),
                    sci("SCI_LINEDOWNEXTEND"),
                    typed("x"),
                ],
                "hellxo",
            ),
        ] {
            editor.update_in(cx, |e, window, cx| {
                e.set_text("hello\nab\nhello", window, cx)
            });
            select(&editor, 4, 4, cx);
            play(steps, cx);
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), expected);
        }
        // LineDelete keeps it too (:4147-4149). From column 4 of the last line, Up stops at the
        // end of "ab" (8); deleting that line leaves the caret at the start of the last line (6),
        // and Up returns to column 4 of the first (4), where a reset goal would give 0.
        editor.update_in(cx, |e, window, cx| {
            e.set_text("hello\nab\nhello", window, cx)
        });
        select(&editor, 13, 13, cx);
        play(
            vec![
                sci("SCI_LINEUP"),
                sci("SCI_LINEDELETE"),
                sci("SCI_LINEUP"),
                typed("x"),
            ],
            cx,
        );
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "hellxo\nhello");
        // SelectAll keeps it too (:2449-2453, 6955-6957): in "abcdef\nab\nabcdef" from 5, Down
        // stops at 9, Select All puts the caret at 0, and Down uses column 5, the end of "ab"
        // (9), where a reset would give column 0 (7).
        editor.update_in(cx, |e, window, cx| {
            e.set_text("abcdef\nab\nabcdef", window, cx)
        });
        select(&editor, 5, 5, cx);
        play(
            vec![
                sci("SCI_LINEDOWN"),
                sci("SCI_SELECTALL"),
                sci("SCI_LINEDOWN"),
            ],
            cx,
        );
        assert_eq!(selection(&editor, cx), (9, 9), "SELECTALL");
    }

    /// The messages that call SetLastXChosen reset it even when they change nothing: DelWordOrLine
    /// (`S/Editor.cxx:3923`) and Paste (:6361-6365). In "abcdef\nx" from 5, Down stops at the
    /// end (8), a word delete there deletes nothing, and Up uses column 1 (1), not 5. In
    /// "hello\nab\nhello" from 4, Down stops at 8, an empty paste inserts nothing, and Down uses
    /// column 2 (11), not 4.
    #[gpui::test]
    async fn a_message_that_changes_nothing_still_resets_the_column(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |e, window, cx| e.set_text("abcdef\nx", window, cx));
        select(&editor, 5, 5, cx);
        play(
            vec![
                sci("SCI_LINEDOWN"),
                sci("SCI_DELWORDRIGHT"),
                sci("SCI_LINEUP"),
            ],
            cx,
        );
        assert_eq!(selection(&editor, cx), (1, 1), "DELWORDRIGHT");
        cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new())));
        editor.update_in(cx, |e, window, cx| {
            e.set_text("hello\nab\nhello", window, cx)
        });
        select(&editor, 4, 4, cx);
        play(
            vec![sci("SCI_LINEDOWN"), sci("SCI_PASTE"), sci("SCI_LINEDOWN")],
            cx,
        );
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "hello\nab\nhello");
        assert_eq!(selection(&editor, cx), (11, 11), "PASTE");
        // Cut in a read-only document cuts nothing but still resets (:2338-2344, 6316-6318).
        editor.update_in(cx, |e, window, cx| {
            e.set_text("hello\nab\nhello", window, cx);
            e.set_read_only(true);
        });
        select(&editor, 4, 4, cx);
        play(
            vec![sci("SCI_LINEDOWN"), sci("SCI_CUT"), sci("SCI_LINEDOWN")],
            cx,
        );
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "hello\nab\nhello");
        assert_eq!(selection(&editor, cx), (11, 11), "read-only CUT");
    }

    /// Every caret moves; a rectangle drops to its main row and moves as a stream
    /// (`S/Editor.cxx:3452-3462`). "abc\nabc\nabc", rows (1,2) and (5,6).
    #[gpui::test]
    async fn vertical_moves_act_at_every_caret_and_collapse_a_rectangle(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (rectangle, expected) in [(false, vec![(6, 6), (10, 10)]), (true, vec![(10, 10)])] {
            model_select(&editor, "abc\nabc\nabc", &[(1, 2), (5, 6)], rectangle, cx);
            play(vec![sci("SCI_LINEDOWN")], cx);
            assert_eq!(
                model_selections(&editor, cx),
                (expected, false),
                "{rectangle}"
            );
        }
    }

    /// PAGEDOWN moves by the rows Zed shows less one (`S/Editor.cxx:317-329`, 3164-3171), read
    /// from the editor at the step.
    #[gpui::test]
    async fn page_moves_by_the_view_s_rows(cx: &mut TestAppContext) {
        let text = (0..300)
            .map(|k| format!("{k:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (window, _, editor) = window(&text, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let rows = editor
            .read_with(cx, |e, _| e.visible_line_count())
            .expect("a drawn editor knows its rows")
            .floor() as usize;
        assert!(rows > 2 && rows < 150, "{rows}");
        select(&editor, 5, 5, cx);
        play(vec![sci("SCI_PAGEDOWN")], cx);
        let line = 1 + (rows - 1);
        assert_eq!(selection(&editor, cx), (4 * line + 1, 4 * line + 1));
        play(vec![sci("SCI_PAGEUPEXTEND")], cx);
        assert_eq!(selection(&editor, cx), (4 * line + 1, 5));
    }

    /// With word wrap on, a display line is not a document line, so a macro with a vertical move
    /// or a wrap form of Home or End is refused before its first step (MACRO-STEP-1).
    #[gpui::test]
    async fn a_wrapped_view_refuses_vertical_moves(cx: &mut TestAppContext) {
        let (window, _, editor) = window("ab\ncd", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update(cx, |e, cx| {
            e.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
        });
        cx.run_until_parked();
        for name in ["SCI_LINEDOWN", "SCI_PAGEUP", "SCI_LINEENDWRAP"] {
            select(&editor, 0, 0, cx);
            play(vec![typed("x"), sci(name), typed("y")], cx);
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "ab\ncd", "{name}");
        }
        // Without wrap the same macro plays.
        editor.update(cx, |e, cx| {
            e.set_soft_wrap_mode(language::language_settings::SoftWrap::None, cx)
        });
        cx.run_until_parked();
        play(vec![typed("x"), sci("SCI_LINEDOWN"), typed("y")], cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "xab\ncyd");
    }

    /// Cut and Copy with an empty selection do nothing in Notepad++ (`S/Editor.cxx:2338-2344`,
    /// `win32/ScintillaWin.cxx:3022-3029`), where Zed's take the whole line
    /// (Z/editor/src/clipboard.rs:376-383). With a selection they take exactly its text, each
    /// part of several ending with the EOL (`S/Editor.cxx:4493-4514`).
    #[gpui::test]
    async fn cut_and_copy_match_scintilla(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let clipboard = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        };
        for (name, ranges, text, copied) in [
            ("SCI_CUT", vec![(1, 1)], "ab\ncd", "keep"),
            ("SCI_COPY", vec![(1, 1)], "ab\ncd", "keep"),
            ("SCI_CUT", vec![(2, 1)], "a\ncd", "b"),
            ("SCI_COPY", vec![(3, 5)], "ab\ncd", "cd"),
            ("SCI_CUT", vec![(0, 1), (3, 4)], "b\nd", "a\nc\n"),
            ("SCI_COPY", vec![(0, 1), (3, 4)], "ab\ncd", "a\nc\n"),
        ] {
            cx.update(|_, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into()))
            });
            model_select(&editor, "ab\ncd", &ranges, false, cx);
            play(vec![sci(name)], cx);
            let what = format!("{name} {ranges:?}");
            assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), text, "{what}");
            assert_eq!(clipboard(cx).as_deref(), Some(copied), "{what}");
        }
    }

    /// Copy and Cut take the document's real line endings (`S/Editor.cxx:4470-4473`, 4503-4508),
    /// though Zed's buffer holds LF: all of "a\r\nb" copies as "a\r\nb". The ending is M1's
    /// (Edit › EOL Conversion), which Zed's `line_ending()` never sees.
    #[gpui::test]
    async fn copy_keeps_crlf(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for name in ["SCI_COPY", "SCI_CUT"] {
            model_select(&editor, "a\nb", &[(0, 3)], false, cx);
            editor.update(cx, |e, cx| {
                let buffer = e.buffer().read(cx).as_singleton().expect("one document");
                crate::documents::convert_eol(&buffer, npp_core::doc::Eol::Windows, cx);
            });
            play(vec![sci(name)], cx);
            let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()));
            assert_eq!(copied.as_deref(), Some("a\r\nb"), "{name}");
        }
    }

    /// Copy and Cut take each break's own bytes (RangeText, `S/Editor.cxx:4470-4473`), not the
    /// EOL mode: all of a file holding "a\r\nb\nc\rd" copies as those bytes. Only the separator
    /// between several selections is the document's EOL (`S/Editor.cxx:4498-4508`).
    #[gpui::test]
    async fn copy_keeps_each_breaks_own_bytes(cx: &mut TestAppContext) {
        let (window, workspace, _) = window("", cx).await;
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let clipboard = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        };
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (case, (name, ranges, copied)) in [
            ("SCI_COPY", vec![(0, 7)], "a\r\nb\nc\rd"),
            ("SCI_CUT", vec![(0, 7)], "a\r\nb\nc\rd"),
            ("SCI_COPY", vec![(0, 1), (2, 5)], "a\r\nb\nc\r\n"),
            ("SCI_CUT", vec![(0, 3), (4, 7)], "a\r\nb\r\nc\rd\r\n"),
        ]
        .into_iter()
        .enumerate()
        {
            // A file of its own: Zed may keep a closed document's buffer, Cut's text and all.
            let path = root.join(format!("mixed-{case}.txt"));
            std::fs::write(&path, b"a\r\nb\nc\rd").expect("seed");
            let open = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(path.clone(), Default::default(), window, cx)
                })
            });
            let item = open.await.expect("opened");
            let editor = cx
                .update(|_, cx| item.act_as::<Editor>(cx))
                .expect("an editor");
            editor.update_in(cx, |editor, window, cx| {
                use editor::MultiBufferOffset;
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges(
                        ranges
                            .iter()
                            .map(|&(a, c)| MultiBufferOffset(a)..MultiBufferOffset(c)),
                    );
                });
            });
            cx.run_until_parked();
            play(vec![sci(name)], cx);
            let what = format!("{name} {ranges:?}");
            assert_eq!(clipboard(cx).as_deref(), Some(copied), "{what}");
            // Close without saving a Cut.
            cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.active_pane().update(cx, |pane, cx| {
                        pane.close_item_by_id(
                            item.item_id(),
                            workspace::SaveIntent::Skip,
                            window,
                            cx,
                        )
                        .detach()
                    })
                })
            });
            cx.run_until_parked();
        }
    }

    /// Scintilla moves over visible lines and skips folded ones (MovePositionSoVisible,
    /// `S/Editor.cxx:917-935`); the model counts document lines, so a fold refuses the macro.
    #[gpui::test]
    async fn folded_lines_refuse_vertical_moves(cx: &mut TestAppContext) {
        let (window, _, editor) = window("ab\ncd\nef", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |e, window, cx| {
            e.fold_ranges(
                vec![editor::MultiBufferOffset(4)..editor::MultiBufferOffset(7)],
                false,
                window,
                cx,
            )
        });
        cx.run_until_parked();
        select(&editor, 0, 0, cx);
        play(vec![typed("x"), sci("SCI_LINEDOWN"), typed("y")], cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "ab\ncd\nef");
    }

    // SelectionMove/TrimOtherSelections (:3749, Selection.cxx:213-246) leaves the
    // second caret at 4 touching [0,4]. Zed would merge them (selections_collection.rs:1398),
    // so a following Cancel/Clear could delete the whole word instead of nothing.
    #[gpui::test]
    async fn model_rejects_a_selection_state_zed_would_merge(cx: &mut TestAppContext) {
        let (window, _, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        model_select(&editor, "abcd", &[(0, 0), (4, 4)], false, cx);
        let result = cx
            .update(|window, cx| super::play_model("SCI_WORDRIGHTENDEXTEND", &editor, window, cx));
        assert!(result.is_err(), "must reject before Zed merges the ranges");
        assert_eq!(model_selections(&editor, cx), (vec![(0, 0), (4, 4)], false));
    }

    /// DELLINELEFT and DELLINERIGHT delete from the caret to the line's start or end, whatever the
    /// selection (`S/Editor.cxx:3897-3906`); the anchor stays, moved to the deletion's start when
    /// inside it (`DeleteChars`). Rightward deletion collapses first (:3874).
    #[gpui::test]
    async fn line_deletes_match_scintilla(cx: &mut TestAppContext) {
        let row = |steps, before, after, result, tessera, difference| Fixture {
            steps,
            text: WORDS,
            before,
            notepad: (after, result),
            tessera: (tessera, result),
            difference,
        };
        check(
            &[
                row(&["SCI_DELLINELEFT"], (6, 6), (0, 0), "r.baz  q", (0, 0), ""),
                row(&["SCI_DELLINELEFT"], (1, 6), (0, 0), "r.baz  q", (0, 0), ""),
                row(
                    &["SCI_DELLINELEFT"],
                    (6, 1),
                    (5, 0),
                    "oo bar.baz  q",
                    (5, 0),
                    "",
                ),
                row(&["SCI_DELLINERIGHT"], (6, 6), (6, 6), "foo ba", (6, 6), ""),
                row(&["SCI_DELLINERIGHT"], (1, 6), (6, 6), "foo ba", (6, 6), ""),
                row(&["SCI_DELLINERIGHT"], (6, 1), (1, 1), "f", (1, 1), ""),
            ],
            cx,
        )
        .await;
    }

    /// CANCEL drops additional selections and keeps the main one (`S/Editor.cxx:4061-4069`);
    /// Zed's Cancel also collapses that one to its caret.
    #[gpui::test]
    async fn cancel_matches_scintilla(cx: &mut TestAppContext) {
        check(
            &[
                Fixture {
                    steps: &["SCI_CANCEL"],
                    text: "abcd",
                    before: (1, 3),
                    notepad: ((1, 3), "abcd"),
                    tessera: ((1, 3), "abcd"),
                    difference: "",
                },
                Fixture {
                    steps: &["SCI_CANCEL"],
                    text: "abcd",
                    before: (2, 2),
                    notepad: ((2, 2), "abcd"),
                    tessera: ((2, 2), "abcd"),
                    difference: "",
                },
            ],
            cx,
        )
        .await;
    }

    /// DELWORDLEFT deletes `NextWordStart(caret, -1)..caret`, DELWORDRIGHT
    /// `caret..NextWordStart(caret, 1)` and DELWORDRIGHTEND `caret..NextWordEnd(caret, 1)`, from
    /// the caret whatever the selection (`S/Editor.cxx:3879-3896`, `S/Document.cxx:2150-2233`).
    /// A leftward delete keeps the anchor, moved as `DeleteChars` moves it; a rightward one first
    /// collapses the selection to its caret (3870-3877). Each of
    /// several carets deletes in turn.
    #[gpui::test]
    async fn word_deletes_match_scintilla(cx: &mut TestAppContext) {
        let row = |steps, text, before, after, result| Fixture {
            steps,
            text,
            before,
            notepad: (after, result),
            tessera: (after, result),
            difference: "",
        };
        check(
            &[
                row(&["SCI_DELWORDLEFT"], WORDS, (13, 13), (8, 8), "foo bar.q"),
                row(&["SCI_DELWORDLEFT"], WORDS, (8, 8), (7, 7), "foo barbaz  q"),
                row(&["SCI_DELWORDLEFT"], WORDS, (4, 4), (0, 0), "bar.baz  q"),
                row(&["SCI_DELWORDLEFT"], WORDS, (2, 2), (0, 0), "o bar.baz  q"),
                row(&["SCI_DELWORDLEFT"], LINE_BREAK, (3, 3), (2, 2), "abcd"),
                row(&["SCI_DELWORDLEFT"], WORDS, (1, 6), (1, 4), "foo r.baz  q"),
                row(&["SCI_DELWORDLEFT"], "é—x", (6, 6), (5, 5), "é—"),
                row(
                    &["SCI_DELWORDRIGHTEND"],
                    WORDS,
                    (0, 0),
                    (0, 0),
                    " bar.baz  q",
                ),
                row(
                    &["SCI_DELWORDRIGHTEND"],
                    WORDS,
                    (3, 3),
                    (3, 3),
                    "foo.baz  q",
                ),
                row(
                    &["SCI_DELWORDRIGHTEND"],
                    WORDS,
                    (7, 7),
                    (7, 7),
                    "foo barbaz  q",
                ),
                row(
                    &["SCI_DELWORDRIGHTEND"],
                    WORDS,
                    (11, 11),
                    (11, 11),
                    "foo bar.baz",
                ),
                row(&["SCI_DELWORDRIGHTEND"], LINE_BREAK, (2, 2), (2, 2), "abcd"),
                row(
                    &["SCI_DELWORDRIGHTEND"],
                    LINE_BREAK,
                    (1, 1),
                    (1, 1),
                    "a\ncd",
                ),
                row(
                    &["SCI_DELWORDRIGHTEND"],
                    WORDS,
                    (9, 4),
                    (4, 4),
                    "foo .baz  q",
                ),
                row(&["SCI_DELWORDRIGHT"], WORDS, (0, 0), (0, 0), "bar.baz  q"),
                row(&["SCI_DELWORDRIGHT"], WORDS, (8, 8), (8, 8), "foo bar.q"),
            ],
            cx,
        )
        .await;
    }

    /// Two carets: each deletes the word before it, the later caret moving back by the earlier
    /// deletion (Editor.cxx:3870-3913).
    #[gpui::test]
    async fn word_delete_acts_at_every_caret(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("ab cd", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    editor::MultiBufferOffset(2)..editor::MultiBufferOffset(2),
                    editor::MultiBufferOffset(5)..editor::MultiBufferOffset(5),
                ])
            })
        });
        play(vec![sci("SCI_DELWORDLEFT")], cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), " ");
        let carets = editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            editor
                .selections
                .all::<editor::MultiBufferOffset>(&snapshot)
                .iter()
                .map(|s| s.head().0)
                .collect::<Vec<_>>()
        });
        assert_eq!(carets, [0, 1]);
        // One undo step, as the macro is.
        cx.dispatch_action(editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "ab cd");
    }

    /// A window on one real file holding `text`, its editor active and focused.
    async fn file_window(
        text: &str,
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("a.txt");
        std::fs::write(&path, text).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("the file's editor");
        window
            .update(cx, |_, window, cx| {
                window.focus(&editor.focus_handle(cx), cx)
            })
            .expect("window");
        cx.run_until_parked();
        (folder, path, window, workspace, editor)
    }

    /// Clone to Other View, Next Tab, then text (Codex m5i): the clone is made in a task
    /// (`commands::view::to_other_view`), and playback waits for it, so Next Tab runs in
    /// the other view, whose one tab is the clone, and the text goes to the cloned document.
    #[gpui::test]
    async fn clone_then_next_tab_then_text_stays_in_the_clone(cx: &mut TestAppContext) {
        let (window, workspace, first) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_FILE_NEW", cx);
        let second = workspace
            .read_with(cx, |w, cx| w.active_item_as::<Editor>(cx))
            .expect("the new editor");
        perform("IDM_VIEW_TAB_PREV", cx);
        let active = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
        assert_eq!(active, Some(first.clone()), "the first document is active");
        play(
            vec![
                Step::Command(command("IDM_VIEW_CLONE_TO_ANOTHER_VIEW").value),
                Step::Command(command("IDM_VIEW_TAB_NEXT").value),
                typed("x"),
            ],
            cx,
        );
        let panes = workspace.read_with(cx, |w, _| w.panes().len());
        assert_eq!(panes, 2, "the clone opened a second view");
        let active = workspace
            .read_with(cx, |w, cx| w.active_item_as::<Editor>(cx))
            .expect("an active editor");
        assert_ne!(active, first, "the clone's view is active");
        assert_eq!(second.read_with(cx, |e, cx| e.text(cx)), "");
        assert_eq!(first.read_with(cx, |e, cx| e.text(cx)), "xone");
    }

    /// Reload of an edited document asks first (NppIO.cpp:588), and playback waits for the
    /// answer and the reload: the text after it goes into the reloaded document.
    #[gpui::test]
    async fn dirty_reload_then_text_keeps_the_text(cx: &mut TestAppContext) {
        let (_folder, _path, window, _workspace, editor) = file_window("disk", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_input("e");
        assert!(
            editor.read_with(cx, |e, cx| e.buffer().read(cx).is_dirty(cx)),
            "the document is edited"
        );
        play(
            vec![Step::Command(command("IDM_FILE_RELOAD").value), typed("x")],
            cx,
        );
        assert!(cx.has_pending_prompt(), "Reload asks");
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "edisk",
            "nothing ran yet"
        );
        cx.simulate_prompt_answer("Yes");
        settle(cx);
        let text = editor.read_with(cx, |e, cx| e.text(cx));
        assert_eq!(
            text.replace('x', ""),
            "disk",
            "the edit is gone and the text kept: {text}"
        );
        // One Undo reverts the text after the reload, which Notepad++'s reload left as the only
        // undo step: it loads the file with undo collection off and empties the undo buffer
        // (`ScintillaComponent/Buffer.cpp:1088`, 2118, 2217).
        cx.dispatch_action(editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "disk");
    }

    /// Save All, then text (Codex m5i): playback waits for the saves, so the file holds the
    /// document as it was at Save All, and the text after it is an unsaved edit.
    #[gpui::test]
    async fn save_all_then_text_saves_only_what_came_before(cx: &mut TestAppContext) {
        let (_folder, path, window, _workspace, editor) = file_window("disk", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_input("e");
        play(
            vec![Step::Command(command("IDM_FILE_SAVEALL").value), typed("x")],
            cx,
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "edisk");
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "exdisk");
        assert!(editor.read_with(cx, |e, cx| e.buffer().read(cx).is_dirty(cx)));
    }

    /// The completion contract (MACRO-PLAY-1): every recordable command is classified. A Zed
    /// action is immediate (`IMMEDIATE`), awaited through a Zed call that returns its task, or
    /// refused (`DETACHED`); none is left to a default. Tessera's own commands return their
    /// completion. The refused list is pinned here.
    #[test]
    fn every_recordable_command_is_awaited_or_refused() {
        let mut detached = Vec::new();
        let mut unperformed = 0;
        for id in npp_core::shortcuts::RECORDABLE_COMMANDS {
            let Err(reason) = super::command_step(*id) else {
                continue;
            };
            assert!(
                !reason.contains("does not know when it is done"),
                "{reason}: a Zed-performed command with no class"
            );
            if reason.contains("does not perform it yet") {
                assert!(!crate::menus::zed_performs(id.name));
                assert!(!crate::menus::performs_own(*id));
                unperformed += 1;
            } else {
                detached.push(id.name);
            }
        }
        assert_eq!(
            detached,
            [
                "IDM_FILE_CLOSEALL",
                "IDM_FILE_CLOSEALL_BUT_CURRENT",
                "IDM_FILE_CLOSEALL_BUT_PINNED",
                "IDM_FILE_CLOSEALL_TOLEFT",
                "IDM_FILE_CLOSEALL_TORIGHT",
                "IDM_FILE_CLOSEALL_UNCHANGED",
            ]
        );
        assert_eq!(unperformed, 1, "commands Tessera does not perform yet");
        for name in super::IMMEDIATE {
            assert!(crate::menus::zed_performs(name), "{name}");
            assert!(
                npp_core::shortcuts::RECORDABLE_COMMANDS
                    .iter()
                    .any(|id| id.name == *name),
                "{name} is not recordable"
            );
        }
    }

    /// A replacement input at several carets (Codex m5i): Zed replaces the same range relative
    /// to each caret (`editor/src/input.rs:43-66`), so the recording selects that range back
    /// from each caret's place before the edit and replays the same text at both.
    #[gpui::test]
    async fn replacement_input_at_two_carets_replays(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let reset = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.set_text("bad bad", window, cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([
                        editor::MultiBufferOffset(3)..editor::MultiBufferOffset(3),
                        editor::MultiBufferOffset(7)..editor::MultiBufferOffset(7),
                    ])
                });
            });
        };
        reset(cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.replay_insert_event("good", Some(-3..0), window, cx)
        });
        cx.run_until_parked();
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "good good");
        let recorded = cx.update(|_, cx| recorded(cx));
        let extend = || sci("SCI_CHARLEFTEXTEND");
        assert_eq!(recorded, [extend(), extend(), extend(), typed("good")]);
        reset(cx);
        play(recorded, cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "good good");
    }

    /// When the replaced range holds different text at each caret, one sequence of Scintilla's
    /// moves cannot select it at both (a supplementary scalar is one step, "be" two), so playback refuses
    /// the recording and says why.
    #[gpui::test]
    async fn uneven_replacement_refuses_the_recording(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // The same two UTF-16 units span one U+1F600 scalar at the first caret and b/e
        // at the second. Scintilla needs one versus two CHARLEFTEXTEND messages.
        let text = "a😀 abe";
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text(text, window, cx);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    editor::MultiBufferOffset(5)..editor::MultiBufferOffset(5),
                    editor::MultiBufferOffset(9)..editor::MultiBufferOffset(9),
                ])
            });
        });
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.replay_insert_event("x", Some(-2..0), window, cx)
        });
        cx.run_until_parked();
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        let after = editor.read_with(cx, |e, cx| e.text(cx));
        perform("IDM_MACRO_PLAYBACKRECORDEDMACRO", cx);
        let prompt = cx.pending_prompt().expect("playback refuses");
        assert!(prompt.1.contains("different lengths"), "{prompt:?}");
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            after,
            "no step ran"
        );
    }

    fn saved_file(cx: &mut VisualTestContext) -> String {
        let path = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join(crate::user_shortcuts::SHORTCUTS)
        });
        std::fs::read_to_string(path).expect("shortcuts.xml")
    }

    /// Save Current Recorded Macro... names the macro and gives it a key, appends it to
    /// `shortcuts.xml`'s macros through the settings door, lists it in the Macro menu, and greys
    /// itself until the next recording (`Notepad_plus.cpp:5952-5991`, 2843); the saved macro
    /// plays from its menu item (`NppCommands.cpp:4380-4386`).
    #[gpui::test]
    async fn save_current_recorded_macro_lists_and_plays_it(cx: &mut TestAppContext) {
        let (window, workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            crate::user_shortcuts::set_key(&[5; 32], cx);
            super::set_macro(vec![typed("x")], cx);
        });
        let before = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).macros.len());
        perform("IDM_MACRO_SAVECURRENTMACRO", cx);
        let dialog = workspace
            .read_with(cx, |w, cx| {
                w.active_modal::<crate::shortcut_mapper::ShortcutDialog>(cx)
            })
            .expect("the Shortcut dialog");
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.set_fields(Some("Add x"), "Ctrl+Alt+Shift+J", window, cx);
            dialog.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        let saved = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).macros);
        assert_eq!(saved.len(), before + 1);
        assert_eq!(saved[before].name, "Add x");
        assert!(
            saved_file(cx)
                .contains(r#"<Macro name="Add x" Ctrl="yes" Alt="yes" Shift="yes" Key="74""#)
        );
        assert!(cx.update(|_, cx| super::macro_saved(cx)));
        let listed = cx.update(|_, cx| crate::menus::shown(cx).map(|state| state.macros.clone()));
        assert!(
            listed.is_some_and(|macros| macros.iter().any(|(_, name)| name == "Add x")),
            "the Macro menu lists it"
        );
        // Saved: Save does nothing until the next recording.
        perform("IDM_MACRO_SAVECURRENTMACRO", cx);
        assert!(
            workspace
                .read_with(cx, |w, cx| w
                    .active_modal::<crate::shortcut_mapper::ShortcutDialog>(cx))
                .is_none()
        );
        cx.dispatch_action(NppCommand {
            id: npp_core::shortcuts::macro_command(before),
        });
        settle(cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "xone");
    }

    /// Run a Macro Multiple Times... plays N times or until the end of file
    /// (`NppBigSwitch.cpp:1683-1818`), and one Undo reverts every run: Notepad++ opens one undo
    /// action per document before the first run and closes them after the last (MACRO-MULTI-1).
    #[gpui::test]
    async fn run_multiple_times_is_one_undo_and_stops_at_eof(cx: &mut TestAppContext) {
        let (window, workspace, editor) = window("a\nb\nc", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            crate::user_shortcuts::set_key(&[5; 32], cx);
            super::set_macro(vec![typed("x"), sci("SCI_LINEDOWN"), sci("SCI_HOME")], cx);
        });
        let run = |selected: usize, count: &str, eof: bool, cx: &mut VisualTestContext| {
            perform("IDM_MACRO_RUNMULTIMACRODLG", cx);
            let dialog = workspace
                .read_with(cx, |w, cx| w.active_modal::<super::RunMacroDialog>(cx))
                .expect("the Run a Macro Multiple Times dialog");
            dialog.update_in(cx, |dialog, window, cx| {
                dialog.set(selected, count, eof, window, cx);
                dialog.confirm(&menu::Confirm, window, cx);
            });
            settle(cx);
        };
        run(0, "2", false, cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "xa\nxb\nc");
        cx.dispatch_action(editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "a\nb\nc");
        select(&editor, 0, 0, cx);
        run(0, "", true, cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "xa\nxb\nxc");
        cx.dispatch_action(editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "a\nb\nc");
    }

    #[gpui::test]
    async fn stop_recording_and_keystrokes_flush_pending_input(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // 1. Typing and Stop Recording in the same frame (before `window.defer` drains) must not
        // drop the last character.
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        let stop = command("IDM_MACRO_STOPRECORDINGMACRO");
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(None, "z", window, cx);
            });
            window.dispatch_action(Box::new(NppCommand { id: stop }), cx);
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| recorded(cx)),
            [typed("z")],
            "Stop Recording must flush pending deferred input"
        );

        // 2. Typing and a keystroke in the same frame must record text before the keystroke.
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(None, "q", window, cx);
            });
            window.defer(cx, |window, cx| {
                super::record_keystroke(&editor::actions::MoveLeft, window, cx);
            });
        });
        cx.run_until_parked();
        perform("IDM_MACRO_STOPRECORDINGMACRO", cx);
        assert_eq!(
            cx.update(|_, cx| recorded(cx)),
            [typed("q"), sci("SCI_CHARLEFT")],
            "keystroke must flush pending deferred input first"
        );
    }

    #[gpui::test]
    async fn run_macro_dialog_runs_current_recording_without_shortcuts_trust(
        cx: &mut TestAppContext,
    ) {
        let (window, workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // Write an untrusted shortcuts.xml (no trust key set) so user_shortcuts::guarded would prompt.
        let path = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join(crate::user_shortcuts::SHORTCUTS)
        });
        std::fs::write(&path, "<NotepadPlus><Macros/></NotepadPlus>").expect("write shortcuts.xml");
        cx.update(|_, cx| super::set_macro(vec![typed("x")], cx));
        perform("IDM_MACRO_RUNMULTIMACRODLG", cx);
        let dialog = workspace
            .read_with(cx, |w, cx| w.active_modal::<super::RunMacroDialog>(cx))
            .expect("RunMacroDialog");
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.set(0, "2", false, window, cx);
            dialog.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert!(
            cx.pending_prompt().is_none(),
            "in-memory current recording must not prompt for shortcuts.xml trust"
        );
        settle(cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "xxone");
    }

    #[gpui::test]
    async fn concurrent_playback_is_ignored_while_already_playing(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("a", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            super::set_macro(vec![typed("x")], cx);
            cx.default_global::<super::Recorder>().phase = super::RecorderPhase::Playing {
                depth: std::num::NonZeroUsize::MIN,
            };
        });
        perform("IDM_MACRO_PLAYBACKRECORDEDMACRO", cx);
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "a",
            "second playback must be ignored while playing"
        );
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        assert!(
            !cx.read(recording),
            "recording must not start while playback is running"
        );
        cx.update(|_, cx| {
            cx.default_global::<super::Recorder>().phase = super::RecorderPhase::Idle;
        });
    }

    #[gpui::test]
    async fn dropped_playback_task_clears_playing_phase(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| {
            let guard = super::PlaybackGuard::enter(cx).expect("enters playing");
            assert!(super::playing(cx));
            drop(guard);
            let _ = (window, &editor);
        });
        cx.run_until_parked();
        assert!(
            !cx.read(super::playing),
            "PlaybackGuard::drop must clear Playing phase on cancellation"
        );
    }
}
