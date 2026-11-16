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
/// Performs `name`; every command here is done when it returns.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    perform(name, workspace, window, cx);
    super::done()
}

fn perform(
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
/// Unicode document (Notepad++ edits UTF-16 files as UTF-8) and for a document in a named code
/// page, which Notepad++ converts to UTF-8 on load (`Buffer.cpp:2284-2295`). Notepad++ names one
/// when the user chooses it or when uchardet detects it, which it does by default
/// (`Buffer.cpp:2262-2266`, `Parameters.h:763`); Zed's detector always names one, so every buffer
/// here is one of those. Notepad++'s
/// default ANSI mode, which holds the file's own bytes (`Buffer.cpp:2306-2312`), waits on M1's
/// registry (`format.code_page == None` on `feat/m1-encodings`).
fn selection_bytes(
    editor: &gpui::Entity<Editor>,
    cx: &mut Context<Workspace>,
) -> Option<Vec<Vec<u8>>> {
    editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?.read(cx);
        // Zed keeps LF; Scintilla holds the document's own line ending (NppCommands.cpp:3610).
        let line_ending = buffer.line_ending().as_str();
        let buffer = buffer.snapshot();
        let snapshot = editor.display_snapshot(cx);
        let selections = editor.selections.all::<MultiBufferOffset>(&snapshot);
        Some(
            selections
                .iter()
                .map(|selection| {
                    buffer
                        .text_for_range(selection.start.0..selection.end.0)
                        .collect::<String>()
                        .replace('\n', line_ending)
                        .into_bytes()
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

    /// A code page Notepad++ knows (chosen, or detected as Zed does) is held as UTF-8 in
    /// Scintilla (`Buffer.cpp:2284-2295`), so "é" hashes C3 A9 under Windows-1252 too.
    #[gpui::test]
    async fn a_code_page_hashes_as_utf8(cx: &mut gpui::TestAppContext) {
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
            Some("66ddcd97cfdeabb2f6fb8a999b4bc76f"),
            "Windows-1252 still hashes UTF-8"
        );
    }
}
