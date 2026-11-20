//! View › Show Symbol › Show End of Line and Show All Characters (docs/spec/06-commands.md,
//! VIEW-SYM-1): each line break's own ending, from M1's registry, drawn at the end of its line as
//! an inlay the caret steps over (`command_seams::eol_inlays_do_not_take_the_caret`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use editor::{Anchor, Editor, Inlay, MultiBufferOffset, ToOffset as _};
use gpui::{App, Context, EntityId, Global, WeakEntity, Window};
use language::BufferEvent;
use npp_core::doc::Eol;
use npp_core::symbols::{eol_label, eol_marks};
use project::InlayId;
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &["IDM_VIEW_EOL", "IDM_VIEW_ALL_CHARACTERS"];

/// The commands here whose handler reaches past the editor (ADR 0021; `tessera-cli run`
/// refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[];

/// Performs `name`; both are done when they return, the marks spliced in the same update.
pub(crate) fn run(
    name: &str,
    _: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        // NppCommands.cpp:2587-2603: the item's check flips and every view shows or hides EOL.
        "IDM_VIEW_EOL" => show_end_of_line(!end_of_line_shown(cx), cx),
        // NppCommands.cpp:2666-2685: every symbol takes the opposite of All Characters' check.
        "IDM_VIEW_ALL_CHARACTERS" => {
            let all = all_characters_shown(cx);
            super::view::show_space_and_tab(!all, cx);
            show_end_of_line(!all, cx);
            super::representations::show_characters(!all, !all, cx);
        }
        _ => {}
    }
    crate::menus::refresh(cx);
    super::done()
}

/// Whether End of Line is shown: `config.xml`'s `eolShow` (`Parameters.cpp:7313`, written back
/// at `:7601`), off by default.
pub(crate) fn end_of_line_shown(cx: &App) -> bool {
    crate::preferences::view_field("eolShow", cx) == "show"
}

/// All Characters' check: every symbol is shown (`allChecked`, NppCommands.cpp:2579-2582,
/// 2598-2601, 2618, 2640).
pub(crate) fn all_characters_shown(cx: &App) -> bool {
    super::view::space_and_tab_shown(cx)
        && end_of_line_shown(cx)
        && super::representations::npc_shown()
        && super::representations::cc_uni_eol_shown()
}

/// Shows or hides the marks in every editor.
fn show_end_of_line(shown: bool, cx: &mut App) {
    crate::preferences::set_view_field("eolShow", if shown { "show" } else { "hide" }, cx);
}

/// Redraws every editor's marks as `eolShow` says.
pub(super) fn apply(cx: &mut App) {
    let editors: Vec<_> = cx
        .default_global::<EolMarks>()
        .editors
        .values()
        .map(|m| m.editor.clone())
        .collect();
    for editor in editors {
        editor.update(cx, sync).ok();
    }
}

#[derive(Default)]
struct EolMarks {
    editors: HashMap<EntityId, Marks>,
}

impl Global for EolMarks {}

/// One editor's marks: a clone in the other view draws its own.
struct Marks {
    editor: WeakEntity<Editor>,
    inlays: Vec<(InlayId, Anchor, Eol)>,
}

/// Every full editor of one document follows its buffer: an edit, a reload, Encode in or an EOL
/// conversion (which may change the format alone and notifies the buffer) redraws its marks.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let id = cx.entity_id();
        let weak = cx.weak_entity();
        // Once per editor, though `init` may run again in one app (each test window's setup).
        if cx.default_global::<EolMarks>().editors.contains_key(&id) {
            return;
        }
        cx.global_mut::<EolMarks>().editors.insert(
            id,
            Marks {
                editor: weak,
                inlays: Vec::new(),
            },
        );
        // After the buffer's own update is over: a multibuffer snapshot taken inside it, while
        // M1 reinterprets the document, left the editor refusing input
        // (`marks_follow_a_reinterpretation_and_leave_it_editable`).
        cx.subscribe(&buffer, |_, _, _: &BufferEvent, cx| later(cx))
            .detach();
        cx.observe(&buffer, |_, _, cx| later(cx)).detach();
        cx.on_release(move |_, cx| {
            if cx.has_global::<EolMarks>() {
                cx.global_mut::<EolMarks>().editors.remove(&id);
            }
        })
        .detach();
        sync(editor, cx);
    })
    .detach();
}

/// Brings the editor's marks up to date once the current update is over.
fn later(cx: &mut Context<Editor>) {
    let editor = cx.weak_entity();
    cx.defer(move |cx| {
        editor.update(cx, sync).ok();
    });
}

/// Ids for the marks' inlays. Zed's REPL, the only other user of `ReplResult` ids, is not in
/// Tessera; that variant draws its text as a small rounded label, as Scintilla's default
/// rounded-rectangle EOL blob (`ScintillaEditView.cpp:1677-1687`).
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// Brings `editor`'s marks to its document's breaks now: a mark that still sits on a break with
/// the same ending stays, the rest are replaced, so typing re-splices only what changed.
fn sync(editor: &mut Editor, cx: &mut Context<Editor>) {
    let id = cx.entity_id();
    let Some(old) = cx
        .try_global::<EolMarks>()
        .and_then(|marks| marks.editors.get(&id))
        .map(|marks| marks.inlays.clone())
    else {
        return;
    };
    if old.is_empty() && !end_of_line_shown(cx) {
        return;
    }
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let mut wanted: HashMap<usize, Eol> = HashMap::new();
    if end_of_line_shown(cx) {
        let (_, mode, exceptions) = super::document_format(&buffer, cx);
        wanted.extend(eol_marks(&buffer.read(cx).text(), Some(mode), &exceptions));
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mut kept = Vec::new();
    let mut remove = Vec::new();
    for (inlay, anchor, eol) in old {
        let offset = anchor.to_offset(&snapshot).0;
        if wanted.get(&offset) == Some(&eol) {
            wanted.remove(&offset);
            kept.push((inlay, anchor, eol));
        } else {
            remove.push(inlay);
        }
    }
    let mut insert = Vec::new();
    for (offset, eol) in wanted {
        let anchor = snapshot.anchor_after(MultiBufferOffset(offset));
        let inlay = Inlay::repl_result(
            NEXT_ID.fetch_add(1, Ordering::Relaxed),
            anchor,
            eol_label(eol),
        );
        kept.push((inlay.id, anchor, eol));
        insert.push(inlay);
    }
    if remove.is_empty() && insert.is_empty() {
        return;
    }
    if let Some(marks) = cx.global_mut::<EolMarks>().editors.get_mut(&id) {
        marks.inlays = kept;
    }
    editor.splice_inlays(&remove, insert, cx);
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::MultiWorkspace;

    fn perform(name: &str, window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) {
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::commands::run(name, workspace, window, cx)
                        .expect("performed")
                        .detach();
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn editor(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> Entity<Editor> {
        window
            .read_with(cx, |multi, cx| {
                multi.workspace().read(cx).active_item_as::<Editor>(cx)
            })
            .expect("window")
            .expect("an editor")
    }

    fn shown(editor: &Entity<Editor>, cx: &mut TestAppContext) -> String {
        cx.run_until_parked();
        editor.update(cx, |editor, cx| editor.display_text(cx))
    }

    /// Show End of Line draws each break's own ending, not the document's mode: a file with CR LF,
    /// LF and CR breaks shows CR LF, LF and CR (`SCI_SETVIEWEOL`, `ScintillaEditView.h:428`). A
    /// conversion, an edit at a line's end and a second document follow; off removes every mark.
    #[gpui::test]
    async fn mixed_endings_show_their_own_mark(cx: &mut TestAppContext) {
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("mixed.txt", b"a\r\nb\nc\rd", cx).await;
        let first = editor(window, cx);
        assert_eq!(shown(&first, cx), "a\nb\nc\nd", "off at launch");
        perform("IDM_VIEW_EOL", window, cx);
        assert_eq!(shown(&first, cx), "aCR LF\nbLF\ncCR\nd");

        // Typing at a line's end goes before its mark.
        buffer.update(cx, |buffer, cx| buffer.edit([(1..1, "x")], None, cx));
        assert_eq!(shown(&first, cx), "axCR LF\nbLF\ncCR\nd");
        // Joining two lines takes the joined break's mark away.
        buffer.update(cx, |buffer, cx| buffer.edit([(4..5, "")], None, cx));
        assert_eq!(shown(&first, cx), "axCR LF\nbcCR\nd");

        // Edit › EOL Conversion changes every mark.
        cx.update(|cx| crate::documents::convert_eol(&buffer, npp_core::doc::Eol::Unix, cx));
        assert_eq!(shown(&first, cx), "axLF\nbcLF\nd");

        // A document opened while it is on shows its marks at once (in this app: a second
        // `one_document` would set the app up again, `config.xml`'s `eolShow` with it).
        let other_folder = tempfile::tempdir().expect("temporary folder");
        let path = other_folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("crlf.txt");
        std::fs::write(&path, b"p\r\nq").expect("write");
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        cx.run_until_parked();
        let other_window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a second window");
        // The file loads on real threads: wait up to about ten seconds, as under load.
        let mut second = None;
        for _ in 0..2000 {
            cx.run_until_parked();
            second = other_window
                .read_with(cx, |multi, cx| {
                    multi.workspace().read(cx).active_item_as::<Editor>(cx)
                })
                .expect("window");
            if second.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let second = second.expect("an editor");
        assert_eq!(shown(&second, cx), "pCR LF\nq");

        perform("IDM_VIEW_EOL", window, cx);
        assert_eq!(shown(&first, cx), "ax\nbc\nd");
        assert_eq!(shown(&second, cx), "p\nq");
    }

    /// A CR LF break draws two labels, CR then LF, as Scintilla draws one representation for
    /// each character (`setCRLF`, `ScintillaEditView.cpp:1690-1699`); no "CRLF" label is drawn.
    #[gpui::test]
    async fn a_cr_lf_break_draws_a_cr_label_and_an_lf_label(cx: &mut TestAppContext) {
        let (_folder, _path, window, _) =
            crate::tests::one_document("crlf.txt", b"a\r\nb", cx).await;
        perform("IDM_VIEW_EOL", window, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();
        let cr = visual.debug_bounds("eol-mark-CR").expect("a CR label");
        let lf = visual.debug_bounds("eol-mark-LF").expect("an LF label");
        assert!(lf.left() >= cr.right(), "LF after CR: {cr:?} {lf:?}");
        assert!(visual.debug_bounds("eol-mark-CRLF").is_none());
    }

    /// Encoding › Character sets on a file Rust text cannot hold reads it again and makes it
    /// editable (ENC-EX-7): with the marks shown, they follow the reload and typing still edits.
    #[gpui::test]
    async fn marks_follow_a_reinterpretation_and_leave_it_editable(cx: &mut TestAppContext) {
        let mut bytes = vec![b'a'; npp_core::codepage::BLOCK_SIZE];
        bytes.extend_from_slice(b"\r\ncaf\xE9\n");
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("late.txt", &bytes, cx).await;
        let first = editor(window, cx);
        perform("IDM_VIEW_EOL", window, cx);
        let id = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| id.name == "IDM_FORMAT_WIN_1252")
            .expect("in the menu");
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::menus::run(workspace, id, window, cx)
                })
            })
            .expect("window");
        for _ in 0..400 {
            cx.run_until_parked();
            if buffer.read_with(cx, |b, _| b.text().ends_with("café\n"))
                && !first.read_with(cx, |e, cx| e.read_only(cx))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(shown(&first, cx).ends_with("aCR LF\ncaféLF\n"));
        window
            .update(cx, |_, window, cx| {
                first.update(cx, |editor, cx| editor.insert("x", window, cx))
            })
            .expect("window");
        assert!(buffer.read_with(cx, |b, _| b.is_dirty()), "editable again");
    }

    /// Show All Characters sets every symbol to the opposite of its own check
    /// (NppCommands.cpp:2666-2685), and each single toggle recomputes that check (2579-2582,
    /// 2598-2601); the menu shows all three.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn all_characters_sets_both_and_follows_them(cx: &mut TestAppContext) {
        let _lock = crate::commands::representations_exclusive();
        let (_folder, _path, window, _) = crate::tests::one_document("a.txt", b"a\r\nb", cx).await;
        let first = editor(window, cx);
        let checks = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                [
                    crate::commands::space_and_tab_shown(cx),
                    crate::commands::end_of_line_shown(cx),
                    crate::commands::all_characters_shown(cx),
                ]
            })
        };
        let menu = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.read(|cx| crate::menus::shown(cx).map(|state| state.symbols))
        };
        perform("IDM_VIEW_TAB_SPACE", window, cx);
        assert_eq!(checks(cx), [true, false, false]);
        perform("IDM_VIEW_ALL_CHARACTERS", window, cx);
        assert_eq!(checks(cx), [true, true, true]);
        assert_eq!(shown(&first, cx), "aCR LF\nb");
        assert_eq!(menu(cx), Some([true, true, true, true, true, false]));
        perform("IDM_VIEW_EOL", window, cx);
        assert_eq!(checks(cx), [true, false, false]);
        assert_eq!(menu(cx), Some([true, false, false, true, true, false]));
        perform("IDM_VIEW_ALL_CHARACTERS", window, cx);
        assert_eq!(checks(cx), [true, true, true]);
        perform("IDM_VIEW_ALL_CHARACTERS", window, cx);
        assert_eq!(checks(cx), [false, false, false]);
        assert_eq!(shown(&first, cx), "a\nb");
    }
}
