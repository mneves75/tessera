//! Macro > Start, Stop and Toggle recording (docs/spec/09-macros-run-tools.md, MACRO-REC-1;
//! docs/specs/m5-commands/macros.md). Notepad++'s three streams arrive from three places: menu
//! commands from the funnel (`menus.rs`), base-layer editor keys from the keystroke observer, and
//! typed text from the pane editors' `InputHandled`.

use editor::{Editor, EditorEvent, MultiBufferOffset};
use gpui::{Action, App, Context, Entity, EntityInputHandler as _, Focusable as _, Global, Window};
use npp_core::macros::{SCI_REPLACESEL, Step, record_command, record_message};
use npp_core::menu::CommandId;
use workspace::{MultiWorkspace, Workspace};

pub(crate) const COMMANDS: &[&str] = &[
    "IDM_MACRO_STARTRECORDINGMACRO",
    "IDM_MACRO_STOPRECORDINGMACRO",
    "IDC_EDIT_TOGGLEMACRORECORDING",
];

/// Notepad++'s `_recordingMacro` and `_macro`: one current macro for the app.
#[derive(Default)]
struct Recorder {
    recording: bool,
    steps: Vec<Step>,
}

impl Global for Recorder {}

pub(crate) fn recording(cx: &App) -> bool {
    cx.try_global::<Recorder>()
        .is_some_and(|recorder| recorder.recording)
}

/// The current macro's steps.
#[cfg(test)]
pub(crate) fn recorded(cx: &App) -> Vec<Step> {
    cx.try_global::<Recorder>()
        .map(|recorder| recorder.steps.clone())
        .unwrap_or_default()
}

/// The three commands are one case: each stops a recording, or clears the macro and starts one
/// (`NppCommands.cpp:1444-1474`).
pub(crate) fn run(_: &str, _: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>) {
    let recorder = cx.default_global::<Recorder>();
    if recorder.recording {
        recorder.recording = false;
    } else {
        recorder.steps.clear();
        recorder.recording = true;
    }
    crate::menus::refresh(cx);
}

fn record(cx: &mut App, f: impl FnOnce(&mut Vec<Step>)) {
    if let Some(recorder) = cx.try_global::<Recorder>()
        && recorder.recording
    {
        f(&mut cx.global_mut::<Recorder>().steps);
    }
}

/// The active pane editor of the window, when it holds focus; the search bar, pickers and prompts
/// are not pane editors (MACRO-REC-1).
fn focused_pane_editor(workspace: &Workspace, window: &Window, cx: &App) -> Option<Entity<Editor>> {
    workspace
        .active_item_as::<Editor>(cx)
        .filter(|editor| editor.focus_handle(cx).contains_focused(window, cx))
}

fn windows_eol(editor: &Entity<Editor>, cx: &App) -> bool {
    editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .is_some_and(|buffer| buffer.read(cx).line_ending() == text::LineEnding::Windows)
}

/// Before the funnel performs `id`: Cut, Copy, Paste and Move Line Up/Down record the Scintilla
/// messages they send when the editor has focus, since Notepad++ records them instead of the
/// command (`npp_core::macros::command_messages`).
pub(crate) fn before_command(id: CommandId, workspace: &Workspace, window: &Window, cx: &mut App) {
    if !recording(cx) {
        return;
    }
    let Some(editor) = focused_pane_editor(workspace, window, cx) else {
        return;
    };
    let has_selection = editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        editor
            .selections
            .all::<MultiBufferOffset>(&snapshot)
            .iter()
            .any(|selection| selection.start != selection.end)
    });
    let steps = npp_core::macros::command_messages(id.name, has_selection);
    record(cx, |recorded| recorded.extend(steps));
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
fn scintilla_message(action: &dyn Action) -> Option<&'static str> {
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
fn record_keystroke(action: &dyn Action, window: &Window, cx: &mut App) {
    let Some(multi) = window.root::<MultiWorkspace>().flatten() else {
        return;
    };
    let workspace = multi.read(cx).workspace().clone();
    let Some(editor) = focused_pane_editor(workspace.read(cx), window, cx) else {
        return;
    };
    let windows = windows_eol(&editor, cx);
    let steps: Vec<Step> = if action.name() == "editor::Newline" {
        let eol = if windows { "\r\n" } else { "\n" };
        eol.chars()
            .map(|ch| Step::Text {
                message: SCI_REPLACESEL,
                wparam: 0,
                text: ch.to_string(),
            })
            .collect()
    } else {
        let Some(message) = scintilla_message(action).and_then(npp_core::macros::value) else {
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

/// Text a pane editor took, once its update is over: text still marked is being composed and is
/// not recorded; the committed text is (`S/Editor.cxx:2179-2182`).
fn record_input(editor: Entity<Editor>, text: String, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        let composing = editor.update(cx, |editor, cx| {
            editor.marked_text_range(window, cx).is_some()
        });
        if composing {
            return;
        }
        let windows = windows_eol(&editor, cx);
        record(cx, |recorded| {
            let step = Step::Text {
                message: SCI_REPLACESEL,
                wparam: 0,
                text,
            };
            record_message(recorded, step, windows);
        });
    });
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
    // Each editor a pane takes is subscribed once, when the workspace adds it.
    cx.observe_new(|_: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        cx.subscribe_in(
            &cx.entity(),
            window,
            |_, _, event: &workspace::Event, window, cx| {
                let workspace::Event::ItemAdded { item } = event else {
                    return;
                };
                let Some(editor) = item.act_as::<Editor>(cx) else {
                    return;
                };
                cx.subscribe_in(
                    &editor,
                    window,
                    |_, editor, event: &EditorEvent, window, cx| {
                        if let EditorEvent::InputHandled { text, .. } = event
                            && recording(cx)
                        {
                            record_input(editor.clone(), text.to_string(), window, cx);
                        }
                    },
                )
                .detach();
            },
        )
        .detach();
    })
    .detach();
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
        npp_core::keys::default_bindings(npp_core::keys::OptionLayout::TypesCharacters)
            .into_iter()
            .find(|(id, _)| id.name == name)
            .map(|(_, chord)| chord.keystroke())
            .expect("a default key")
    }

    /// A window set up as `main` sets Tessera up, with its keymap, the search bar, and one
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
            search::init(cx);
            crate::add_search_bars(cx);
            crate::keymap::load(cx);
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

    /// Keys and text in the search bar record nothing; the pane editor's do (MACRO-REC-1).
    #[gpui::test]
    async fn search_bar_typing_not_recorded(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = window("one", cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        perform("IDM_MACRO_STARTRECORDINGMACRO", cx);
        cx.dispatch_action(zed_actions::buffer_search::Deploy::find());
        cx.run_until_parked();
        assert!(!cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx)));
        cx.simulate_input("on");
        cx.simulate_keystrokes("left backspace");
        cx.run_until_parked();
        assert!(cx.update(|_, cx| recorded(cx)).is_empty());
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
}
