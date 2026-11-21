//! What the command line asks of the files it names beyond opening them as tabs (CLI-APP-1 and
//! CLI-TOOL-1 in docs/spec/11-cli-and-launch.md): a folder or a wildcard opens the files it
//! matches (`doOpen`, `NppIO.cpp:513-560`). The launch and `tessera-cli` (`cli_server`) both
//! call it before VIEW-OPEN-1.2's "Create it?", which a wildcard never gets (`NppIO.cpp:364`).

use std::path::{Path, PathBuf};

use gpui::{AnyWindowHandle, AsyncApp, PromptLevel};
use npp_core::search::filters::{Filters, Walk};

use crate::find_in_files::{Files, Scope};

/// More files than this from one argument are asked about first (`NppIO.cpp:533`).
const MANY: usize = 200;

/// The files a folder or wildcard argument opens (`doOpen`, `NppIO.cpp:355-360, 513-531`), in
/// `getMatchedFileNames`' order over Find in Files' walk (SRCH-FIF-1), hidden folders left out:
/// a folder, every file under it; a path with `*` or `?` that names nothing, the files of its
/// folder whose name its last part matches (`PathMatchSpec`, ignoring case), in sub-folders too
/// with `-r`. `None` for any other argument, which opens as a file: one that exists, whatever its
/// name, or one VIEW-OPEN-1.2 asks about.
fn matched(path: &Path, recursive: bool) -> Option<Vec<PathBuf>> {
    let (folder, pattern, sub_folders) = match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => (path.to_path_buf(), "*".to_owned(), true),
        Ok(_) => return None,
        Err(_) => {
            if !path.as_os_str().to_string_lossy().contains(['*', '?']) {
                return None;
            }
            let pattern = path.file_name()?.to_string_lossy().into_owned();
            (path.parent()?.to_path_buf(), pattern, recursive)
        }
    };
    let scope = Scope {
        folder,
        filters: Filters::single(&pattern),
        walk: Walk {
            sub_folders,
            hidden_folders: false,
        },
    };
    // A folder that does not open (a wildcard in it) matches nothing, as `FindFirstFile` fails.
    Some(Files::of(scope).map(Files::paths).unwrap_or_default())
}

/// `paths` with each folder or wildcard replaced by the files it matches, walked off the UI
/// thread; more than 200 from one argument ask `NbFileToOpenImportantWarning` in `window` first,
/// and No leaves them all out (`NppIO.cpp:533-549`).
pub(crate) async fn open_arguments(
    paths: Vec<PathBuf>,
    recursive: bool,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Vec<PathBuf> {
    let mut kept = Vec::with_capacity(paths.len());
    for path in paths {
        let probe = path.clone();
        let found = cx
            .background_executor()
            .spawn(async move { matched(&probe, recursive) })
            .await;
        let Some(files) = found else {
            kept.push(path);
            continue;
        };
        if files.len() > MANY && !many_ok(files.len(), window, cx).await {
            continue;
        }
        kept.extend(files);
    }
    kept
}

/// Yes to `NbFileToOpenImportantWarning` (`NppIO.cpp:535-541`).
async fn many_ok(count: usize, window: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    let answer = window.update(cx, |_, window, cx| {
        let (_, text) = crate::localization::message(
            cx,
            "NbFileToOpenImportantWarning",
            "Amount of files to open is too large",
            "$INT_REPLACE$ files are about to be opened.\rAre you sure to open them?",
            count as i64,
            None,
        );
        window.prompt(PromptLevel::Warning, &text, None, &["Yes", "No"], cx)
    });
    match answer {
        Ok(answer) => answer.await.ok() == Some(0),
        Err(_) => false,
    }
}
