//! Tools › MD5, SHA-1, SHA-256 and SHA-512 › Generate... and Generate from files...
//! (`NppCommands.cpp:3580-3676`; docs/spec/09-macros-run-tools.md, HASH-2): Notepad++'s
//! `HashFromTextDlg` and `HashFromFilesDlg` (`MISC/md5/md5Dlgs.cpp`, `md5Dlgs.rc`) as modal
//! dialogs (CMD-DIALOG-1). The digests are `npp_core::hash`'s.

use std::path::PathBuf;

use editor::{Editor, EditorEvent};
use gpui::{
    App, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    PathPromptOptions, Subscription, Window,
};
use npp_core::hash::{Algorithm, files_listing, per_line_digests, reader_digest, text_digest};
use ui::{Button, ToggleState, h_flex, prelude::*};
use workspace::{ModalView, Workspace};

use crate::dialog;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the clipboard (Copy) and files chosen in a panel (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_TOOL_MD5_GENERATE",
    "IDM_TOOL_MD5_GENERATEFROMFILE",
    "IDM_TOOL_SHA1_GENERATE",
    "IDM_TOOL_SHA1_GENERATEFROMFILE",
    "IDM_TOOL_SHA256_GENERATE",
    "IDM_TOOL_SHA256_GENERATEFROMFILE",
    "IDM_TOOL_SHA512_GENERATE",
    "IDM_TOOL_SHA512_GENERATEFROMFILE",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let algorithm = match name {
        "IDM_TOOL_MD5_GENERATE" | "IDM_TOOL_MD5_GENERATEFROMFILE" => Algorithm::Md5,
        "IDM_TOOL_SHA1_GENERATE" | "IDM_TOOL_SHA1_GENERATEFROMFILE" => Algorithm::Sha1,
        "IDM_TOOL_SHA256_GENERATE" | "IDM_TOOL_SHA256_GENERATEFROMFILE" => Algorithm::Sha256,
        _ => Algorithm::Sha512,
    };
    if name.ends_with("FROMFILE") {
        dialog::open(workspace, window, cx, |window, cx| {
            HashFiles::new(algorithm, window, cx)
        });
    } else {
        dialog::open(workspace, window, cx, |window, cx| {
            HashText::new(algorithm, window, cx)
        });
    }
    super::done()
}

/// The digest's name in the dialogs' titles and buttons (`md5Dlgs.cpp:290-327`, `655-690`).
fn label(algorithm: Algorithm) -> &'static str {
    match algorithm {
        Algorithm::Md5 => "MD5",
        Algorithm::Sha1 => "SHA-1",
        Algorithm::Sha256 => "SHA-256",
        Algorithm::Sha512 => "SHA-512",
    }
}

fn copy_result(result: &Entity<Editor>, cx: &mut App) {
    let text = dialog::text(result, cx);
    // Copy to Clipboard copies only a result there is (md5Dlgs.cpp:211-228, 617-633).
    if !text.is_empty() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// "Generate...": the digest of the typed text, or of each line, updated as the text changes
/// (`md5Dlgs.cpp:579-615`).
pub(crate) struct HashText {
    algorithm: Algorithm,
    each_line: bool,
    text: Entity<Editor>,
    result: Entity<Editor>,
    _edits: Subscription,
}

impl HashText {
    fn new(algorithm: Algorithm, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = dialog::text_box(false, window, cx);
        let result = dialog::text_box(true, window, cx);
        let edits = cx.subscribe_in(&text, window, |this, _, event, window, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                this.refresh(window, cx);
            }
        });
        Self {
            algorithm,
            each_line: false,
            text,
            result,
            _edits: edits,
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = dialog::text(&self.text, cx);
        let digest = if self.each_line {
            per_line_digests(self.algorithm, &text)
        } else {
            text_digest(self.algorithm, &text)
        };
        self.result
            .update(cx, |result, cx| result.set_text(digest, window, cx));
    }

    fn set_each_line(&mut self, each_line: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.each_line = each_line;
        self.refresh(window, cx);
        cx.notify();
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for HashText {}

impl ModalView for HashText {}

impl Focusable for HashText {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for HashText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let title = format!("Generate {} digest", label(self.algorithm));
        dialog::frame("HashText", &title, cx)
            .on_action(cx.listener(Self::cancel))
            .child(
                dialog::check(
                    "hash-each-line",
                    "Treat each line as a separate string",
                    self.each_line,
                )
                .on_click(move |state, window, cx| {
                    let each_line = *state == ToggleState::Selected;
                    this.update(cx, |this, cx| this.set_each_line(each_line, window, cx))
                        .ok();
                }),
            )
            .child(dialog::boxed_area(&self.text, cx))
            .child(dialog::boxed_area(&self.result, cx))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("hash-copy", "Copy to Clipboard")
                            .on_click(cx.listener(|this, _, _, cx| copy_result(&this.result, cx))),
                    )
                    .child(
                        Button::new("hash-close", "Close")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
    }
}

/// "Generate from files...": the chosen files' paths and their digests (`md5Dlgs.cpp:122-208`).
pub(crate) struct HashFiles {
    algorithm: Algorithm,
    paths: Entity<Editor>,
    result: Entity<Editor>,
}

impl HashFiles {
    fn new(algorithm: Algorithm, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            algorithm,
            paths: dialog::text_box(true, window, cx),
            result: dialog::text_box(true, window, cx),
        }
    }

    /// "Choose files to generate ...": macOS's open panel, several files at once
    /// (`doOpenMultiFilesDlg`, 124-127), started in the open and save folder (FILE-DIR-1).
    pub(crate) fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        };
        let chosen = crate::commands::file::open_panel_on(window, None, options, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                this.update_in(cx, |this, window, cx| this.hash(paths, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Hashes `paths` off the main thread, each streamed in chunks (`reader_digest`), and shows
    /// the listing; a run that gives none leaves the lists as they were (203-206).
    fn hash(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let algorithm = self.algorithm;
        let digests = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|path| {
                    let digest = std::fs::File::open(&path)
                        .and_then(|file| reader_digest(algorithm, file))
                        .ok();
                    (path.to_string_lossy().into_owned(), digest)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let digests = digests.await;
            let files: Vec<(&str, Option<String>)> = digests
                .iter()
                .map(|(path, digest)| (path.as_str(), digest.clone()))
                .collect();
            if let Some((paths, results)) = files_listing(algorithm, &files) {
                this.update_in(cx, |this, window, cx| {
                    this.paths
                        .update(cx, |box_, cx| box_.set_text(paths, window, cx));
                    this.result
                        .update(cx, |box_, cx| box_.set_text(results, window, cx));
                })
                .ok();
            }
        })
        .detach();
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for HashFiles {}

impl ModalView for HashFiles {}

impl Focusable for HashFiles {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.result.focus_handle(cx)
    }
}

impl Render for HashFiles {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = label(self.algorithm);
        // Notepad++ titles SHA-512's dialog "SHA-1" (md5Dlgs.cpp:316-320), a slip Tessera does
        // not copy.
        let title = format!("Generate {name} digest from files");
        dialog::frame("HashFiles", &title, cx)
            .on_action(cx.listener(Self::cancel))
            .child(
                h_flex().child(
                    Button::new("hash-choose", format!("Choose files to generate {name}..."))
                        .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx))),
                ),
            )
            .child(dialog::boxed_area(&self.paths, cx))
            .child(dialog::boxed_area(&self.result, cx))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("hash-copy", "Copy to Clipboard")
                            .on_click(cx.listener(|this, _, _, cx| copy_result(&this.result, cx))),
                    )
                    .child(
                        Button::new("hash-close", "Close")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::VisualTestContext;
    use npp_core::hash::digest;

    use super::*;
    use crate::commands::edit::tests::{editor_window, send};

    fn text(field: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        field.read_with(cx, |field, cx| field.text(cx))
    }

    /// Generate...: the digest follows the typed text, then each line's once "each line" is on;
    /// Copy to Clipboard copies it (`md5Dlgs.cpp:359-510`, 579-633).
    #[gpui::test]
    async fn generate_hashes_the_typed_text(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        send("IDM_TOOL_SHA256_GENERATE", &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| workspace.active_modal::<HashText>(cx))
            .expect("the dialog is open");
        let field = dialog.read_with(cx, |dialog, _| dialog.text.clone());
        field.update_in(cx, |field, window, cx| field.set_text("a\nb", window, cx));
        cx.run_until_parked();
        let result = dialog.read_with(cx, |dialog, _| dialog.result.clone());
        assert_eq!(text(&result, cx), digest(Algorithm::Sha256, b"a\r\nb"));
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.set_each_line(true, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(
            text(&result, cx),
            format!(
                "{}\n{}\n",
                digest(Algorithm::Sha256, b"a"),
                digest(Algorithm::Sha256, b"b")
            )
        );
        dialog.update(cx, |dialog, cx| copy_result(&dialog.result, cx));
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some(text(&result, cx))
        );
    }

    /// Generate from files...: each file's path, and its digest beside its name; an unreadable
    /// MD5 file is skipped (`md5Dlgs.cpp:130-206`).
    #[gpui::test]
    async fn generate_from_files_lists_paths_and_digests(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let folder = tempfile::tempdir().expect("folder");
        let one = folder.path().join("one.txt");
        std::fs::write(&one, b"abc").expect("write");
        let gone = folder.path().join("gone.txt");
        send("IDM_TOOL_MD5_GENERATEFROMFILE", &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| workspace.active_modal::<HashFiles>(cx))
            .expect("the dialog is open");
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.hash(vec![one.clone(), gone], window, cx)
        });
        cx.run_until_parked();
        let (paths, result) = dialog.read_with(cx, |dialog, _| {
            (dialog.paths.clone(), dialog.result.clone())
        });
        assert_eq!(text(&paths, cx), format!("{}\n", one.display()));
        assert_eq!(
            text(&result, cx),
            "900150983cd24fb0d6963f7d28e17f72  one.txt\n"
        );
    }
}
