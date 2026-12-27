//! Tessera's handlers for the Tools menu (docs/spec/09-macros-run-tools.md, HASH-1). Each cites
//! its `NppCommands.cpp` line at v8.9.9.

use editor::{Editor, MultiBufferOffset};
use gpui::{ClipboardItem, Context, Window};
use npp_core::hash::{Algorithm, selection_digest};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the clipboard (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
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

/// Each selection's bytes as Scintilla holds them, which `SCI_GETSELTEXT` returns: UTF-8 with
/// every break as its own bytes (`super::document_view`). Notepad++ edits UTF-16 files as UTF-8,
/// converts a code-page file to UTF-8 on load (`Buffer.cpp:2284-2295`), and on the UTF-8 system
/// code page Tessera runs (ADR 0006) holds an ANSI file's own bytes, which are its UTF-8 text.
fn selection_bytes(
    editor: &gpui::Entity<Editor>,
    cx: &mut Context<Workspace>,
) -> Option<Vec<Vec<u8>>> {
    editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let (_, _, view, to_view) = super::document_view(&buffer, cx);
        let snapshot = editor.display_snapshot(cx);
        let selections = editor.selections.all::<MultiBufferOffset>(&snapshot);
        Some(
            selections
                .iter()
                .map(|selection| {
                    view.as_bytes()[to_view(selection.start.0)..to_view(selection.end.0)].to_vec()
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

    /// The digest covers the bytes Scintilla holds for the selection, each break as it really
    /// ends, up to the first NUL, since `SCI_GETSELTEXT`'s buffer goes to `strlen`
    /// (`NppCommands.cpp:3598-3620`, 3677-3730): all of "a\r\nb\nc\0d" read through M1 hashes
    /// "a\r\nb\nc", not the EOL mode's "a\r\nb\r\nc".
    #[gpui::test]
    async fn selection_hash_uses_document_bytes_and_stops_at_nul(cx: &mut gpui::TestAppContext) {
        let (_folder, _path, window, _) =
            crate::tests::one_document("nul.txt", b"a\r\nb\nc\0d", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.select_all(&editor::actions::SelectAll, window, cx)
        });
        send("IDM_TOOL_MD5_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("1560896e820ec84caa27cc6813cf2bcf"),
            "md5 of a CR LF b LF c"
        );
        send("IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("5aecdf775ccf109670b2a18c5b43105ca48df3fedc2a6e707aa90cdfefe74843")
        );
    }

    /// A CRLF document hashes the CR LF Scintilla holds (NppCommands.cpp:3610), not the LF Zed
    /// keeps after normalizing (`Z/worktree/src/worktree.rs:7400`). The ending is M1's.
    #[gpui::test]
    async fn selection_digest_keeps_the_documents_line_endings(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "«a\nbˇ»", cx);
        editor.update(cx, |editor: &mut Editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
            crate::documents::convert_eol(&buffer, npp_core::doc::Eol::Windows, cx);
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
