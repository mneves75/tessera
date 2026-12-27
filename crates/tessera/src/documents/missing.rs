//! `doOpen`'s path that names no file (`NppIO.cpp:364-429`; docs/spec/03-editing.md,
//! VIEW-OPEN-1.2): asked about before the open, in the window the files open in.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{AnyWindowHandle, AsyncApp, PromptLevel};

/// VIEW-OPEN-1.2 (`NppIO.cpp:364-429`): of `paths`, those to open. A path that names no file, in
/// a folder that exists, is asked about (`CreateNewFileOrNot`); Yes creates it empty through the
/// door and keeps it, No drops it. A file that appeared meanwhile is kept and not touched. One
/// whose folder is missing gets `OpenFileNoFolderError` and is dropped. `fs` is the one the open
/// reads through, so both see the same files.
pub(crate) async fn settle_missing(
    paths: Vec<PathBuf>,
    fs: Arc<dyn ::fs::Fs>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Vec<PathBuf> {
    let mut kept = Vec::with_capacity(paths.len());
    for path in paths {
        // Anything at the name, a dangling link included, is the normal open's to handle.
        if fs.path_exists(&path) {
            kept.push(path);
            continue;
        }
        let shown = path.display().to_string();
        let folder = path.parent().unwrap_or(Path::new("/"));
        if !fs.is_dir(folder).await {
            let folder = folder.display().to_string();
            tell(window, cx, |cx| {
                let (_, text) = crate::localization::message(
                    cx,
                    "OpenFileNoFolderError",
                    "Cannot open file",
                    "\"$STR_REPLACE1$\" cannot be opened:\nFolder \"$STR_REPLACE2$\" doesn't exist.",
                    0,
                    None,
                );
                // `NppIO.cpp:413-414`: the two markers `messageBox` does not fill in.
                text.replace("$STR_REPLACE1$", &shown)
                    .replace("$STR_REPLACE2$", &folder)
            })
            .await;
            continue;
        }
        // The folder's state as the question opens: Yes creates the file only if no file is at
        // the name then (exclusive), so one that appears before or while the question is open is
        // never overwritten.
        let approved = safe_save::FileBinding::destination(&path);
        if matches!(approved, Ok(safe_save::FileBinding::File { .. })) {
            log::info!("{shown} appeared before create prompt, opened as it is");
            kept.push(path);
            continue;
        }
        let answer = window.update(cx, |_, window, cx| {
            let (_, text) = crate::localization::message(
                cx,
                "CreateNewFileOrNot",
                "Create new file",
                "\"$STR_REPLACE$\" doesn't exist. Create it?",
                0,
                Some(&shown),
            );
            window.prompt(PromptLevel::Info, &text, None, &["Yes", "No"], cx)
        });
        let yes = match answer {
            Ok(answer) => answer.await.ok() == Some(0),
            Err(_) => false,
        };
        if !yes {
            continue;
        }
        let creating = cx.update(|cx| crate::fs::write_chosen(&path, Vec::new(), approved, cx));
        match creating.await {
            Ok(()) => kept.push(path),
            Err(error) if fs.path_exists(&path) => {
                log::info!("{shown} appeared while asked about, opened as it is: {error:#}");
                kept.push(path);
            }
            Err(error) => {
                log::error!("create {shown}: {error:#}");
                tell(window, cx, |cx| {
                    crate::localization::message(
                        cx,
                        "CreateNewFileError",
                        "Create new file",
                        "Cannot create the file \"$STR_REPLACE$\".",
                        0,
                        Some(&shown),
                    )
                    .1
                })
                .await;
            }
        }
    }
    kept
}

/// One message with an OK button, in `window`, answered before the next path.
async fn tell(window: AnyWindowHandle, cx: &mut AsyncApp, text: impl FnOnce(&gpui::App) -> String) {
    let shown = window.update(cx, |_, window, cx| {
        let text = text(cx);
        window.prompt(PromptLevel::Warning, &text, None, &["OK"], cx)
    });
    if let Ok(answer) = shown {
        answer.await.ok();
    }
}
