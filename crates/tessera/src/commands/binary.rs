//! Edit › Paste Special › Copy, Cut and Paste Binary Content (`NppCommands.cpp:555-633`,
//! `:665-707`; docs/spec/03-editing.md, EDIT-BIN-1). Notepad++ puts the selection's bytes on the
//! clipboard as `CF_TEXT` and their length in its own `CF_NPPTEXTLEN` format, so a paste keeps NUL
//! bytes and the exact length. Tessera writes the bytes as `public.utf8-plain-text` and the
//! length, eight bytes little-endian, as the private type [`LENGTH_TYPE`]. The bytes are the
//! document's Notepad++ view, each break as its own bytes, and a paste goes back through the
//! document registry as one undoable edit (`Documents::apply_view_edits`).

use std::ffi::CString;
use std::ops::Range;

use editor::{Editor, MultiBufferOffset};
use gpui::{App, Context, Entity, Window};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the pasteboard (ADR 0021;
/// `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_EDIT_COPY_BINARY",
    "IDM_EDIT_CUT_BINARY",
    "IDM_EDIT_PASTE_BINARY",
];

/// `CF_NPPTEXTLEN` (`Notepad_plus.h:79`, "Notepad++ Binary Length") as a private pasteboard type.
const LENGTH_TYPE: &str = "org.tessera.binary-length";
const TEXT_TYPE: &str = "public.utf8-plain-text";

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if let Some(editor) = workspace.active_item_as::<Editor>(cx) {
        perform(name, &editor, window, cx);
    }
    super::done()
}

fn perform(name: &str, editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some(documents) = crate::documents::global(cx) else {
        return;
    };
    let Some((Some(format), read_only)) = documents.format_of(&buffer, cx) else {
        return;
    };
    let based_on = buffer.read(cx).text_snapshot();
    let Ok(view) = npp_core::doc::view(&based_on.text(), &format) else {
        return;
    };
    // Every selection in document order, in view offsets, and the main one.
    let (ranges, main) = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let newest = editor.selections.newest_anchor().id;
        let all = editor.selections.all::<MultiBufferOffset>(&display);
        let main = all.iter().position(|s| s.id == newest).unwrap_or(0);
        let ranges: Vec<Range<usize>> = all
            .iter()
            .map(|s| view.to_view(s.start.0)..view.to_view(s.end.0))
            .collect();
        (ranges, main)
    });
    let mut edit = |ranges: &[Range<usize>], inserted: &str, cx: &mut App| {
        // `SCI_REPLACESEL` clears every selection, then the text goes at the main one
        // (`Editor::ClearSelection`, Editor.cxx); the caret ends after it (`SCI_ADDTEXT`).
        if read_only {
            return;
        }
        let at = ranges[main].start;
        let mut edits: Vec<(Range<usize>, &str)> =
            ranges.iter().map(|range| (range.clone(), "")).collect();
        edits[main].1 = inserted;
        edits.retain(|(range, text)| !range.is_empty() || !text.is_empty());
        if edits.is_empty() {
            return;
        }
        let removed_before: usize = ranges[..main].iter().map(|range| range.len()).sum();
        let caret_view = at - removed_before + inserted.len();
        let applied = match view.apply(&edits) {
            Ok(applied) => applied,
            Err(error) => {
                log::error!("Binary content: the view edits do not apply: {error:?}");
                return;
            }
        };
        if let Err(refusal) = documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx)
        {
            log::error!("Binary content: the buffer refused the edits: {refusal:?}");
            return;
        }
        let mut after = String::new();
        let mut last = 0;
        for (range, text) in &edits {
            after.push_str(&view.text()[last..range.start]);
            after.push_str(text);
            last = range.end;
        }
        after.push_str(&view.text()[last..]);
        let caret = super::comment::lf_offset(&after, caret_view);
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(caret)..MultiBufferOffset(caret)])
            });
        });
    };
    match name {
        "IDM_EDIT_COPY_BINARY" | "IDM_EDIT_CUT_BINARY" => {
            // `SCI_GETSELTEXT`: the selections' bytes, in document order (deviation: Zed has no
            // rectangular selection whose rows Scintilla would join with EOLs).
            let bytes: Vec<u8> = ranges
                .iter()
                .flat_map(|range| view.text().as_bytes()[range.clone()].iter().copied())
                .collect();
            if bytes.is_empty() {
                return;
            }
            if !write_pasteboard(&bytes) {
                return;
            }
            if name == "IDM_EDIT_CUT_BINARY" {
                edit(&ranges, "", cx);
            }
        }
        _ => {
            let Some((text, length)) = read_pasteboard() else {
                return;
            };
            let bytes = match length {
                // `safeLen`: the length, but never past the clipboard's bytes.
                Some(length) => &text[..text.len().min(length)],
                // No length: `SCI_REPLACESEL` of a C string, up to its first NUL.
                None => &text[..text.iter().position(|&b| b == 0).unwrap_or(text.len())],
            };
            let inserted = String::from_utf8_lossy(bytes).into_owned();
            edit(&ranges, &inserted, cx);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// A private pasteboard's name the tests use instead of the general one.
    static TEST_PASTEBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn ns_string(text: &str) -> Option<Retained<AnyObject>> {
    let text = CString::new(text).ok()?;
    // SAFETY: a NUL-terminated UTF-8 string, copied by NSString.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

/// The pasteboard the commands use: the general one, or the tests' own.
///
/// # Safety
///
/// Call it inside an autorelease pool, on the thread that owns that pool.
unsafe fn pasteboard() -> Option<Retained<AnyObject>> {
    #[cfg(test)]
    let name = TEST_PASTEBOARD.with(|name| name.borrow().clone());
    #[cfg(not(test))]
    let name: Option<String> = None;
    // SAFETY: NSPasteboard class methods with an NSString argument.
    unsafe {
        match name {
            Some(name) => msg_send![class!(NSPasteboard), pasteboardWithName: &*ns_string(&name)?],
            None => msg_send![class!(NSPasteboard), generalPasteboard],
        }
    }
}

fn ns_data(bytes: &[u8]) -> Option<Retained<AnyObject>> {
    // SAFETY: NSData copies `length` bytes from a valid pointer.
    unsafe {
        msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()]
    }
}

/// Empties the pasteboard and puts `bytes` and their length on it; false when it refuses.
fn write_pasteboard(bytes: &[u8]) -> bool {
    autoreleasepool(|_| {
        // SAFETY: AppKit pasteboard calls with the argument types their selectors declare.
        unsafe {
            let Some(pasteboard) = pasteboard() else {
                return false;
            };
            let (Some(text), Some(length), Some(text_type), Some(length_type)) = (
                ns_data(bytes),
                ns_data(&(bytes.len() as u64).to_le_bytes()),
                ns_string(TEXT_TYPE),
                ns_string(LENGTH_TYPE),
            ) else {
                return false;
            };
            let _: isize = msg_send![&*pasteboard, clearContents];
            let wrote: bool = msg_send![&*pasteboard, setData: &*text, forType: &*text_type];
            if !wrote {
                return false;
            }
            let _: bool = msg_send![&*pasteboard, setData: &*length, forType: &*length_type];
            true
        }
    })
}

/// The pasteboard's plain-text bytes and the length beside them, if any; None without text.
fn read_pasteboard() -> Option<(Vec<u8>, Option<usize>)> {
    autoreleasepool(|_| {
        // SAFETY: AppKit pasteboard calls with the argument types their selectors declare; the
        // data's bytes are copied before the pool drains.
        unsafe {
            let pasteboard = pasteboard()?;
            let data_of = |kind: &str| -> Option<Vec<u8>> {
                let data: Option<Retained<AnyObject>> =
                    msg_send![&*pasteboard, dataForType: &*ns_string(kind)?];
                let data = data?;
                let length: usize = msg_send![&*data, length];
                let bytes: *const std::ffi::c_void = msg_send![&*data, bytes];
                if bytes.is_null() {
                    return Some(Vec::new());
                }
                Some(std::slice::from_raw_parts(bytes.cast::<u8>(), length).to_vec())
            };
            let text = data_of(TEXT_TYPE)?;
            let length = data_of(LENGTH_TYPE)
                .and_then(|bytes| <[u8; 8]>::try_from(bytes.as_slice()).ok())
                .map(|bytes| u64::from_le_bytes(bytes) as usize);
            Some((text, length))
        }
    })
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{Entity, VisualTestContext};

    use super::*;
    use crate::commands::edit::tests::send;
    use crate::highlight::tests::{file, window_with};

    fn use_test_pasteboard(name: &str) {
        TEST_PASTEBOARD.with(|pasteboard| *pasteboard.borrow_mut() = Some(name.to_string()));
    }

    fn select(editor: &Entity<Editor>, range: Range<usize>, cx: &mut VisualTestContext) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)])
            })
        });
    }

    fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        editor.update(cx, |editor, cx| editor.text(cx))
    }

    /// Cut Binary Content takes the selection's bytes, NUL and CR LF included, with their length;
    /// Paste Binary Content puts back exactly those bytes, as one undo step.
    #[gpui::test]
    async fn binary_content_keeps_nul_bytes_and_length(cx: &mut gpui::TestAppContext) {
        use_test_pasteboard("org.tessera.test.binary.roundtrip");
        let (_folder, path) = file("a.txt", "ab\r\nc\r\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update(cx, |editor, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                buffer.edit(
                    [(MultiBufferOffset(1)..MultiBufferOffset(1), "\0")],
                    None,
                    cx,
                )
            })
        });
        select(&editor, 0..4, cx);
        send("IDM_EDIT_CUT_BINARY", &workspace, cx);
        assert_eq!(text(&editor, cx), "c\n");
        assert_eq!(
            read_pasteboard(),
            Some((b"a\0b\r\n".to_vec(), Some(5))),
            "the view's bytes and their length"
        );
        select(&editor, 1..1, cx);
        send("IDM_EDIT_PASTE_BINARY", &workspace, cx);
        assert_eq!(text(&editor, cx), "ca\0b\n\n");
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx)
        });
        assert_eq!(text(&editor, cx), "c\n", "one Undo");
    }

    /// Without the length, Paste Binary Content pastes the text up to its first NUL, as
    /// `SCI_REPLACESEL` reads a C string; a length past the text is cut to the text.
    #[gpui::test]
    async fn paste_without_length_stops_at_nul(cx: &mut gpui::TestAppContext) {
        use_test_pasteboard("org.tessera.test.binary.plain");
        let (_folder, path) = file("a.txt", "x\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // SAFETY: inside the pool `pasteboard` requires; each message is sent to a live, retained
        // NSPasteboard, NSData or NSString with the argument and return types its selector
        // declares, and `ns_data` copies the five bytes of a static slice.
        autoreleasepool(|_| unsafe {
            let pasteboard = pasteboard().expect("pasteboard");
            let _: isize = msg_send![&*pasteboard, clearContents];
            let data = ns_data(b"ab\0cd").expect("data");
            let _: bool = msg_send![&*pasteboard, setData: &*data, forType: &*ns_string(TEXT_TYPE).expect("type")];
        });
        select(&editor, 0..1, cx);
        send("IDM_EDIT_PASTE_BINARY", &workspace, cx);
        assert_eq!(text(&editor, cx), "ab\n");
    }
}
