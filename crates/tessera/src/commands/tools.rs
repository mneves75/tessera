//! Tessera's handlers for the Tools menu (docs/spec/09-macros-run-tools.md, HASH-1). Each cites
//! its `NppCommands.cpp` line at v8.9.9.

use editor::{Editor, MultiBufferOffset};
use gpui::{ClipboardItem, Context, Window};
use npp_core::hash::{Algorithm, selection_digest};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_TOOL_MD5_GENERATEINTOCLIPBOARD",
    "IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD",
    "IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD",
    "IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let algorithm = match name {
        // NppCommands.cpp:3598-3620
        "IDM_TOOL_MD5_GENERATEINTOCLIPBOARD" => Algorithm::Md5,
        // NppCommands.cpp:3677-3730, one case for the three SHA digests.
        "IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD" => Algorithm::Sha1,
        "IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD" => Algorithm::Sha256,
        "IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD" => Algorithm::Sha512,
        _ => return,
    };
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    if let Some(digest) = selection_bytes(&editor, cx).and_then(|selections| {
        let slices: Vec<&[u8]> = selections.iter().map(Vec::as_slice).collect();
        selection_digest(algorithm, &slices)
    }) {
        cx.write_to_clipboard(ClipboardItem::new_string(digest));
    }
}

/// Each selection's bytes as Scintilla holds them, which `SCI_GETSELTEXT` returns: UTF-8 for a
/// Unicode document (Notepad++ edits UTF-16 files as UTF-8), the code page's bytes for any other
/// encoding, here Zed's encoder for the buffer's encoding.
fn selection_bytes(
    editor: &gpui::Entity<Editor>,
    cx: &mut Context<Workspace>,
) -> Option<Vec<Vec<u8>>> {
    editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?.read(cx);
        let encoding = buffer.encoding();
        let unicode = encoding == encoding_rs::UTF_8
            || encoding == encoding_rs::UTF_16LE
            || encoding == encoding_rs::UTF_16BE;
        // Zed keeps LF; Scintilla holds the document's own line ending (NppCommands.cpp:3610).
        let line_ending = buffer.line_ending().as_str();
        let buffer = buffer.snapshot();
        let snapshot = editor.display_snapshot(cx);
        let selections = editor.selections.all::<MultiBufferOffset>(&snapshot);
        Some(
            selections
                .iter()
                .map(|selection| {
                    let part: String = buffer
                        .text_for_range(selection.start.0..selection.end.0)
                        .collect::<String>()
                        .replace('\n', line_ending);
                    if unicode {
                        part.into_bytes()
                    } else {
                        encoding.encode(&part).0.into_owned()
                    }
                })
                .collect(),
        )
    })
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::VisualTestContext;

    use super::super::edit::tests::{editor_window, send, set_marked};

    fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    /// Generate from selection into clipboard (NppCommands.cpp:3598-3620, 3677-3730): one
    /// non-empty selection's digest, lowercase hex; several selections or none copy nothing.
    #[gpui::test]
    async fn selection_digest_goes_to_the_clipboard(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "«abcˇ»", cx);
        send("IDM_TOOL_MD5_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("900150983cd24fb0d6963f7d28e17f72")
        );
        send("IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        set_marked(&editor, "«aˇ»«bˇ»c", cx);
        send("IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            "two selections copy nothing"
        );
        set_marked(&editor, "abˇc", cx);
        send("IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert!(
            clipboard(cx).is_some_and(|text| text.starts_with("ba7816bf")),
            "an empty selection copies nothing"
        );
    }

    /// A CRLF document hashes the CR LF Scintilla holds (NppCommands.cpp:3610), not the LF Zed
    /// keeps after normalizing (`Z/worktree/src/worktree.rs:7400`).
    #[gpui::test]
    async fn selection_digest_keeps_the_documents_line_endings(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "«a\nbˇ»", cx);
        editor.update(cx, |editor: &mut Editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
            buffer.update(cx, |buffer, cx| {
                buffer.set_line_ending(text::LineEnding::Windows, cx)
            });
        });
        send("IDM_TOOL_MD5_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("65d5f03c46e62e3f2babbe712d2ce464"),
            "md5 of a CR LF b"
        );
    }

    /// A document in a code page hashes its bytes in that code page, not UTF-8.
    #[gpui::test]
    async fn selection_digest_uses_the_documents_bytes(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "«éˇ»", cx);
        send("IDM_TOOL_MD5_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("66ddcd97cfdeabb2f6fb8a999b4bc76f"),
            "UTF-8"
        );
        editor.update(cx, |editor: &mut Editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
            buffer.update(cx, |buffer, _| {
                buffer.set_encoding(encoding_rs::WINDOWS_1252)
            });
        });
        send("IDM_TOOL_MD5_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("3406877694691ddd1dfb0aca54681407"),
            "Windows-1252"
        );
    }
}
